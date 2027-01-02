//! Opens a process descriptor for a process and owns the value
//! `pidfd_open` returns only once `/proc` shows it as a process descriptor
//! of that process.
//!
//! A seccomp filter or a tracer of the calling process can answer
//! `pidfd_open` in the kernel's place, with 0 or with the number of a
//! descriptor the process already holds. An owner that takes the number on
//! trust waits and signals through a descriptor that another part of the
//! process owns, and closes it. [`of_child`] and [`of_process`] own the
//! value after these checks:
//!
//! - `proc_root` opens `/proc` and `proc_numbers_caller` reads the caller's
//!   status there, ahead of the `pidfd_open`, to check that `/proc` numbers
//!   processes in the caller's PID namespace.
//! - `returned` refuses 0 as a descriptor number.
//! - `names_process` reads the value's `fdinfo` beneath that `/proc`,
//!   through a lookup that crosses no mount point, as a bounded regular
//!   file for which `fstatfs` reports the process file system and that
//!   stands on the device of the caller's status, with the process ID on
//!   the record's leading `Pid:` line.
//! - For [`of_child`], `waits` finds through the value a process the
//!   caller may wait on, and `parented` reads the calling process as that
//!   process's parent.
//!
//! If validation of a `pidfd_open` result fails, the module neither owns
//! nor closes the value and sends no signal through it, so an open
//! process descriptor can remain unowned in the caller.
//!
//! The module owns the positive number an open of `/proc` or of a record
//! returns as soon as the open returns, ahead of every status call on it,
//! and never owns or closes 0. `identifies` then checks that the
//! descriptor and the opened name identify the same file by device and
//! inode, and the later checks read through the owned descriptor. The
//! module closes each record once its checks pass or fail, and each root
//! that fails a check. A refused status call is a failed check, so each
//! failed call closes every `/proc` descriptor it owns. A root that
//! passes its checks stays open in the [`Proc`] that [`check_proc`]
//! returns, until the caller drops that `Proc`. [`of_child`] and
//! [`of_process`] each open a root, check it and close it when the call
//! returns.
//!
//! The checks show what the value names and do not show that it is new: a
//! positive value that the process already held as a process descriptor
//! of the same process passes every check. While another party answers
//! `pidfd_open` in the kernel's place, the ownership of a returned process
//! descriptor requires that, from `pidfd_open` through the adoption, the
//! only process descriptor of that process in the caller's descriptor
//! table is the one the call opens, across every task that shares the
//! table. The ownership of a root or
//! a record rests on the kernel answering its open: where another party
//! answers the open with a positive number the process already holds, the
//! module owns that number and closes it, whatever file it names.
//!
//! The checks rest on two premises they do not establish. `/proc` is the
//! kernel's process file system: the type `fstatfs` reports does not
//! authenticate a mount. And the kernel itself answers the calls the
//! checks make: the
//! module refuses 0 from an open, a status call that wrote nothing and a
//! read longer than it asked for, and trusts every other answer.
//!
//! The lookups need `openat2` (Linux 5.6) and the wait through the value
//! Linux 5.4. The module builds for 64-bit Linux.

use std::ffi::{CStr, CString};
use std::fs::File;
use std::io;
use std::os::fd::{AsFd, AsRawFd, BorrowedFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

/// Opens a process descriptor for `child`, a child of the calling process
/// that the caller has not waited for, and owns it once every check of
/// [the module](self) succeeds: the value is a process descriptor of the
/// process that holds process ID `child`, the caller may wait on that
/// process, and the calling process is its parent.
///
/// The caller holds `child` unreaped from its creation through this call,
/// so the process ID names that child at the open. Where the kernel has
/// released the child before the open, as it does for a process that
/// ignores `SIGCHLD`, the ID can name another process, which the parent
/// check refuses unless it is another child of the caller.
///
/// # Errors
///
/// - The error of the open of `/proc` or of the read of the caller's
///   status, and `InvalidData` where `/proc` numbers processes in another
///   PID namespace than the caller's. `pidfd_open` is then not called.
/// - The `pidfd_open` error unchanged, including `ESRCH` when no process
///   holds process ID `child`. No other error of this call carries an OS
///   error code.
/// - When `pidfd_open` returns a value below `-1`, or returns `-1` with `errno` outside `1..=MAX_ERRNO`, `of_child` returns an `InvalidData` error whose `raw_os_error()` is `None`.
/// - `InvalidData` for 0 from `pidfd_open`, `InvalidInput` for an ID of 0
///   or above `pid_t`'s range, for which `pidfd_open` is not called, and
///   each failed check's error, which leaves the value open and unowned.
pub fn of_child(child: u32) -> io::Result<OwnedFd> {
    check_proc()?.of_child(child)
}

/// Opens a process descriptor for the process that holds process ID
/// `process` at the call and owns it once [the module](self) reads the
/// value as a process descriptor of that process. The process need not be
/// a child of the caller, so this call makes neither the wait nor the
/// parent check of [`of_child`]: whether `process` still names the process
/// the caller means is the caller's to establish.
///
/// # Errors
///
/// As [`of_child`], less the errors of the wait and of the parent check.
pub fn of_process(process: u32) -> io::Result<OwnedFd> {
    check_proc()?.of_process(process)
}

#[derive(Debug)]
pub struct Proc {
    root: File,
    numbered: u64,
}

impl Proc {
    pub fn of_child(&self, child: u32) -> io::Result<OwnedFd> {
        open_descriptor(child, &self.root, self.numbered)
    }

    pub fn of_process(&self, process: u32) -> io::Result<OwnedFd> {
        let (fd, _) = named(process, &self.root, self.numbered)?;
        // SAFETY: `named` just read `fd`, in this thread's descriptor table, as
        // an open process descriptor of the process that holds `process`.
        // Where the kernel answered the `pidfd_open`, `fd` is the new
        // descriptor of that call, which this value alone owns. Where a
        // seccomp filter or a tracer answered in the kernel's place, `fd`
        // passed the check because the process already held, at that number, a
        // process descriptor of that same process. The check accepts that
        // case, so the ownership of `fd` requires that, from `pidfd_open`
        // through the adoption, the only process descriptor of that process
        // in the caller's descriptor table is the one the call opens, across
        // every task that shares the table.
        // `named` verifies the identity of `fd` when `self.root` is the
        // kernel's process file system and the kernel answers every call
        // `named` uses for verification.
        Ok(unsafe { OwnedFd::from_raw_fd(fd) })
    }
}

pub fn check_proc() -> io::Result<Proc> {
    let checked = numbered_proc().and_then(|proc| {
        shows_descriptors(&proc)?;
        Ok(proc)
    });
    checked.map_err(refused)
}

fn shows_descriptors(proc: &Proc) -> io::Result<()> {
    let held = proc.root.as_raw_fd();
    let entry = format!("thread-self/fdinfo/{held}");
    let read = record(&proc.root, Path::new(&entry), FDINFO_LIMIT).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("read the fdinfo of descriptor {held}, the held `/proc`: {error}"),
        )
    })?;
    if read.device != proc.numbered {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the fdinfo of descriptor {held}, the held `/proc`, stands on another file \
                 system than the caller's status"
            ),
        ));
    }
    Ok(())
}

fn refused(error: io::Error) -> io::Error {
    io::Error::new(error.kind(), format!("check `/proc`: {error}"))
}

/// One argument slot of a raw system call: the machine word Linux reads
/// from each argument register on 64-bit targets.
pub(crate) type Word = libc::c_long;

// Casting `usize` to `Word` preserves every address bit.
const _: () = assert!(size_of::<usize>() == size_of::<Word>());

/// `raw` passes `number` and the six `c_long` words in order to the
/// variadic `syscall` wrapper, and returns the call's value, or -1 with the
/// thread's last error set.
///
/// # Safety
///
/// The caller must supply each argument in the form `number` requires: a
/// descriptor the caller holds open across the call, a descriptor number
/// the call only queries, a value such as `AT_FDCWD` or a process ID, 0
/// for a null pointer that `number` reads as absent, or an address. Each
/// address the kernel reads or writes through, whether a word or an
/// integer stored in memory the call reads, is an integer the caller took
/// from a pointer by `expose_provenance` or by an `as` cast, which exposes
/// the pointer's provenance as well. For each address, the caller must
/// permit every read and write the call performs through the original
/// pointer. That memory, and each range the kernel reaches through an
/// address stored in it, stays valid for every access the call starts,
/// including accesses after `raw` returns. Each byte the call writes, a
/// partial write on an error included, leaves each live Rust value valid
/// for its type. Where such a write changes a value that a safety
/// invariant covers, such as a length that unsafe code trusts, the
/// invariant holds again before any code relies on it. `number` names a
/// call that either ends the process or returns at most once, to its
/// caller on the calling thread. A handler, callback or later kernel
/// action that the call registers must be safe at each time it runs. The
/// call's effect must leave each descriptor, mapping and thread that Rust
/// code owns in the state its owner relies on, and each resource that Rust
/// code borrows in the state its owner and the borrow rely on.
pub(crate) unsafe fn raw(number: libc::c_long, words: [Word; 6]) -> libc::c_long {
    let [first, second, third, fourth, fifth, sixth] = words;
    // SAFETY: `__errno_location` returns the address of the calling
    // thread's `errno`, which lives as long as the thread.
    unsafe { *libc::__errno_location() = 0 };
    // SAFETY: the caller's contract covers the words the call uses, and
    // the kernel ignores each word past the call's own arguments.
    unsafe { libc::syscall(number, first, second, third, fourth, fifth, sixth) }
}

/// The kernel's highest error number. A call that fails returns the
/// negated error number, a value in `-MAX_ERRNO..=-1`.
pub(crate) const MAX_ERRNO: libc::c_int = 4095;

/// [`decoded`] returns `Err(UNDECODED)` when `result < -1`, or when `result == -1` and the calling thread's `errno` falls outside `1..=MAX_ERRNO`.
pub(crate) const UNDECODED: libc::c_int = -2;

/// `result` follows the `syscall` and `clock_gettime` convention: -1
/// signals failure, and `errno` identifies the error.
/// `decoded` reads the calling thread's `errno`, so the caller passes the result of that thread's latest C library call.
pub(crate) fn decoded(result: libc::c_long) -> Result<libc::c_long, libc::c_int> {
    if result >= 0 {
        return Ok(result);
    }
    let errno = io::Error::last_os_error().raw_os_error().unwrap_or(0);
    if result == -1 && (1..=MAX_ERRNO).contains(&errno) {
        Err(errno)
    } else {
        Err(UNDECODED)
    }
}

/// How a raw call failed, as [`decoded`] reads its result: a value and no text, so a caller that must ask the
/// allocator for nothing reads a failure whole. [`Failed::told`] is the error with its text, for a caller that
/// asks for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Failed {
    /// -1 beside this error number of the kernel's, in `1..=MAX_ERRNO`.
    Errno(libc::c_int),
    /// This result, below -1 or -1 beside no error number of the kernel's.
    Undecoded(libc::c_long),
    /// This result, zero or above, where the call's one success result is another.
    Unexpected(libc::c_long),
}

impl Failed {
    /// Reads `result`, which is not its call's success, as [`decoded`] does, and so under that function's rule
    /// on the calling thread's `errno`.
    pub(crate) fn of(result: libc::c_long) -> Self {
        match decoded(result) {
            Err(UNDECODED) => Self::Undecoded(result),
            Err(errno) => Self::Errno(errno),
            Ok(other) => Self::Unexpected(other),
        }
    }

    /// The error of a `call` that failed so: the kernel's error number as an OS error, and each other result as
    /// `InvalidData` with its text and no OS code. The text asks the allocator for memory, and an error
    /// number asks for none.
    #[must_use]
    pub fn told(self, call: &str) -> io::Error {
        let told = match self {
            Self::Undecoded(result) => {
                format!("`{call}` returned {result} beside no error number of the kernel's")
            }
            Self::Errno(errno) => return io::Error::from_raw_os_error(errno),
            Self::Unexpected(other) => {
                format!("`{call}` returned {other}, and its one success result is 0")
            }
        };
        io::Error::new(io::ErrorKind::InvalidData, told)
    }
}

/// For `result == -1`, `failed` uses the calling thread's `errno` if it lies in `1..=MAX_ERRNO`.
/// Callers must preserve `errno` between the failed call and `failed`.
pub(crate) fn failed(call: &str, result: libc::c_long) -> io::Error {
    Failed::of(result).told(call)
}

/// `answered` sets the calling thread's `errno` to 0 immediately before
/// calling `made`, so a -1 that `made` returns with `errno` unwritten
/// leaves `errno` at 0. A result of `made` other than 0 is returned as a
/// value, with no text built and no request to the allocator.
///
/// # Errors
///
/// How the call failed, as [`Failed`] states.
pub fn answered(made: impl FnOnce() -> libc::c_long) -> Result<(), Failed> {
    // SAFETY: `__errno_location` returns the address of the calling
    // thread's `errno`, which lives as long as the thread.
    unsafe { *libc::__errno_location() = 0 };
    match made() {
        0 => Ok(()),
        result => Err(Failed::of(result)),
    }
}

/// `wrapped` is [`answered`] with its failure told as the error of `call`
/// ([`Failed::told`]).
pub fn wrapped(call: &str, made: impl FnOnce() -> libc::c_long) -> io::Result<()> {
    answered(made).map_err(|failed| failed.told(call))
}

/// A seccomp filter's `SECCOMP_RET_ERRNO` answer can return 0 for a call
/// that returns a descriptor number, and descriptor 0 can be one the
/// process already holds, so `returned` rejects 0.
/// For a negative `result`, `returned` produces an error whose OS code is the calling thread's `errno` only when `result == -1` and `errno` lies in `1..=MAX_ERRNO`.
/// Callers must pass `result` before any other call sets `errno`.
pub(crate) fn returned(call: &str, result: libc::c_long) -> io::Result<RawFd> {
    if result < 0 {
        return Err(failed(call, result));
    }
    if result == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`{call}` returned 0, which is refused as a descriptor number"),
        ));
    }
    RawFd::try_from(result).map_err(io::Error::other)
}

/// Opens `/proc` and returns it with the device of the caller's status
/// there, once [`proc_numbers_caller`] has read that status as one of the
/// caller's PID namespace.
///
/// # Errors
///
/// The error of [`proc_root`] or of [`proc_numbers_caller`].
fn numbered_proc() -> io::Result<Proc> {
    let root = proc_root()?;
    let numbered = proc_numbers_caller(&root)?;
    Ok(Proc { root, numbered })
}

/// Calls `pidfd_open` for process ID `process` and returns the value with
/// the ID as a `pid_t` once [`returned`] admits the value as a descriptor
/// number and [`names_process`] reads it as a process descriptor of the
/// process that holds the ID. `pidfd_open` needs Linux 5.3 or later.
///
/// # Errors
///
/// - `InvalidInput`, ahead of the `pidfd_open`, for an ID of 0 or above
///   `pid_t`'s range, which names no one process.
/// - The `pidfd_open` error, including `ESRCH` when no process holds
///   process ID `process`.
/// - When `pidfd_open` returns a value below `-1`, or returns `-1` with `errno` outside `1..=MAX_ERRNO`, [`failed`] returns an `InvalidData` error whose `raw_os_error()` is `None`.
/// - `returned` rejects descriptor 0 from `pidfd_open`.
/// - If the check fails, `named` returns its error and leaves the value
///   open and unowned in the caller.
fn named(process: u32, root: &File, numbered: u64) -> io::Result<(RawFd, libc::pid_t)> {
    let pid = libc::pid_t::try_from(process).ok().filter(|pid| *pid > 0);
    let pid = pid.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{process} is no ID of one process"),
        )
    })?;
    // SAFETY: `pidfd_open` takes a process ID and flags by value and touches
    // no memory.
    let fd = unsafe { raw(libc::SYS_pidfd_open, [Word::from(pid), 0, 0, 0, 0, 0]) };
    let fd = returned("pidfd_open", fd)?;
    names_process(root, fd, pid, numbered)?;
    Ok((fd, pid))
}

/// Opens a process descriptor for the process that holds process ID
/// `child` at the call and takes ownership of the descriptor after three
/// checks succeed: [`names_process`] reads it as a process descriptor of
/// that process, [`waits`] finds through it a process the caller may wait
/// on (its child, or a process it traces), and [`parented`] reads the
/// calling process as that process's parent.
///
/// # Errors
///
/// - The errors of [`named`].
/// - If a later check fails, `open_descriptor` returns that check's error
///   and leaves the descriptor opened by `pidfd_open` open and unowned in
///   the caller.
pub(crate) fn open_descriptor(child: u32, root: &File, numbered: u64) -> io::Result<OwnedFd> {
    let (fd, pid) = named(child, root, numbered)?;
    waits(fd).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "`pidfd_open` returned {fd}, through which no wait finds process {pid}: {error}"
            ),
        )
    })?;
    parented(root, fd, pid, numbered)?;
    // SAFETY: `named` just read `fd`, in this thread's descriptor table, as
    // an open process descriptor of the process that holds `pid`. Where the
    // kernel answered the `pidfd_open`, `fd` is the new descriptor of that
    // call, which this value alone owns. Where a seccomp filter or a
    // tracer answered in the kernel's place, `fd` passed the check because
    // the process already held, at that number, a process descriptor of
    // that same process. The checks pass in that case, so the ownership of
    // `fd` requires that, from `pidfd_open` through the adoption, the only
    // process descriptor of that process in the caller's descriptor table
    // is the one the call opens, across every task that shares the table.
    // The checks identify what `fd` names, but other code can close or replace `fd` before adoption.
    // `waits` found through `fd` a process this process may wait on, and
    // `parented` read this process as that process's parent. The three
    // readings hold where `root` is the kernel's process file system and
    // the kernel answered each call the checks made, the module's two
    // premises.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// `waits` asks through `descriptor` for the state of a process the caller
/// may wait on: its child, or a process it traces. With `WNOHANG` and
/// `WNOWAIT` the call returns at once and
/// preserves any available exit status for a later wait. `waitid` on a
/// process descriptor needs Linux 5.4 or later.
///
/// # Errors
///
/// `waitid` reports `ECHILD` when `descriptor` names any other process or
/// a process the kernel has already reaped. `waits` returns `InvalidData`
/// when a `waitid` that returned 0 left the signal-number sentinel in
/// `state`: the kernel writes 0 there for a running process and `SIGCHLD`
/// for an exited one.
pub(crate) fn waits(descriptor: RawFd) -> io::Result<()> {
    let written = waited(descriptor, libc::WEXITED | libc::WNOHANG | libc::WNOWAIT)?;
    if written != 0 && written != libc::SIGCHLD {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "`waitid` returned 0 and wrote no state",
        ));
    }
    Ok(())
}

/// `waited` returns the value left in `state.si_signo`: 0 for a running
/// child, `SIGCHLD` for an exited child, and [`UNWRITTEN`] if `waitid`
/// leaves the field unchanged.
///
/// # Errors
///
/// `waited` returns an error if `descriptor` cannot be represented as
/// `libc::id_t` or if `waitid` fails.
fn waited(descriptor: RawFd, options: libc::c_int) -> io::Result<libc::c_int> {
    let id = libc::id_t::try_from(descriptor).map_err(io::Error::other)?;
    // SAFETY: `siginfo_t` holds integers and pointers alone, so all-zero
    // bytes are a value of it.
    let mut state: libc::siginfo_t = unsafe { std::mem::zeroed() };
    state.si_signo = UNWRITTEN;
    // SAFETY: `waitid` takes the ID's kind, the ID and the options by
    // value and writes `state`, storage for one `siginfo_t`. The kernel
    // returns `EBADF` for an unassigned descriptor number.
    wrapped("waitid", || unsafe {
        libc::c_long::from(libc::waitid(libc::P_PIDFD, id, &raw mut state, options))
    })?;
    Ok(state.si_signo)
}

/// A caller stores `UNWRITTEN` in `si_signo` before a `waitid`. If
/// `waitid` returns 0 and `si_signo` still equals `UNWRITTEN`, the caller
/// can distinguish an unwritten record from a record containing zero.
pub const UNWRITTEN: libc::c_int = -1;

/// `names_process` checks that `fd` in the calling thread's descriptor
/// table is a process descriptor for `pid`: in
/// `/proc/thread-self/fdinfo/<fd>` the first line after the generic fields
/// reads `Pid:\t{pid}`.
/// [`record`] reads the entry, a regular file of at most [`FDINFO_LIMIT`]
/// bytes.
/// If the `Pid:` line retains the ID of a released process, a process
/// descriptor of an earlier holder of `pid` also passes.
///
/// # Errors
///
/// - The error of a read that fails, which includes `NotFound` for a closed
///   `fd` and for a missing `/proc`.
/// - The check returns `InvalidData` for zero `Pid:` lines, multiple `Pid:`
///   lines, a single line that differs from `Pid:\t{pid}`, or a `Pid:` line
///   that follows another file-type-specific line.
pub(crate) fn names_process(
    root: &File,
    fd: RawFd,
    pid: libc::pid_t,
    numbered: u64,
) -> io::Result<()> {
    let entry = format!("thread-self/fdinfo/{fd}");
    let read = record(root, Path::new(&entry), FDINFO_LIMIT).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("`pidfd_open` returned {fd}, whose fdinfo is unread: {error}"),
        )
    })?;
    shows_process(&read, fd, pid, numbered)
}

fn shows_process(read: &Record, fd: RawFd, pid: libc::pid_t, numbered: u64) -> io::Result<()> {
    if read.device != numbered {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "`pidfd_open` returned {fd}, whose fdinfo stands on another file system \
                 than the caller's status"
            ),
        ));
    }
    let info = std::str::from_utf8(&read.bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    if !names_pid(info, pid) {
        let named: Vec<&str> = info
            .lines()
            .filter(|line| line.starts_with("Pid:"))
            .collect();
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "`pidfd_open` returned {fd}, which is no process descriptor of \
                 process {pid}: its fdinfo holds the `Pid:` lines {named:?}"
            ),
        ));
    }
    Ok(())
}

pub(crate) const FDINFO_LIMIT: u64 = 4 << 10;
pub(crate) const STATUS_LIMIT: u64 = 1 << 20;

/// `parented` checks that the calling process is the parent of process
/// `pid`: `{pid}/status` beneath `root` stands on the device `numbered`
/// of the caller's status and holds one `PPid:` line, which reads the
/// caller's process ID. The kernel writes a traced process's real parent
/// on that line.
///
/// # Errors
///
/// The error of a read that fails, `NotFound` once the kernel has
/// released process `pid`; `InvalidData` for a record on another device
/// and for zero `PPid:` lines, several, or one that names another
/// process.
pub(crate) fn parented(root: &File, fd: RawFd, pid: libc::pid_t, numbered: u64) -> io::Result<()> {
    let entry = format!("{pid}/status");
    let read = record(root, Path::new(&entry), STATUS_LIMIT).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!(
                "`pidfd_open` returned {fd} for process {pid}, whose status is unread: {error}"
            ),
        )
    })?;
    shows_parent(&read, fd, pid, numbered)
}

fn shows_parent(read: &Record, fd: RawFd, pid: libc::pid_t, numbered: u64) -> io::Result<()> {
    if read.device != numbered {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "`pidfd_open` returned {fd} for process {pid}, whose status stands on another \
                 file system than the caller's status"
            ),
        ));
    }
    let status = String::from_utf8_lossy(&read.bytes);
    let own = std::process::id();
    if !child_of(&status, own) {
        let parents: Vec<&str> = status
            .lines()
            .filter(|line| line.starts_with("PPid:"))
            .collect();
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "`pidfd_open` returned {fd} for process {pid}, which is no child of process \
                 {own}: its status holds the `PPid:` lines {parents:?}"
            ),
        ));
    }
    Ok(())
}

pub(crate) fn child_of(status: &str, parent: u32) -> bool {
    let mut parents = status.lines().filter(|line| line.starts_with("PPid:"));
    parents.next() == Some(format!("PPid:\t{parent}").as_str()) && parents.next().is_none()
}

#[derive(Debug)]
pub(crate) struct Record {
    pub(crate) bytes: Vec<u8>,
    pub(crate) device: u64,
}

/// `STATX_MNT_ID` in `stx_mask` marks `stx_mnt_id` as valid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Seen {
    kind: libc::mode_t,
    device: (u32, u32),
    inode: u64,
    mount: Option<u64>,
}

const STATX_TYPE: u32 = 0x0001;
const STATX_INO: u32 = 0x0100;
const STATX_MNT_ID: u32 = 0x1000;

pub(crate) fn seen(dir: RawFd, name: &CStr, flags: libc::c_int) -> io::Result<Seen> {
    // SAFETY: `statx` holds integers alone, so all-zero bytes are a value
    // of it.
    let mut found: libc::statx = unsafe { std::mem::zeroed() };
    let mask = STATX_TYPE | STATX_INO | STATX_MNT_ID;
    // SAFETY: `statx` reads the NUL-terminated `name`, which lives through
    // the call, and writes `found`, storage for one `statx`. It takes
    // `dir`, a descriptor number or `AT_FDCWD`, by value and only queries
    // the file that `dir` and `name` give.
    let read = unsafe {
        raw(
            libc::SYS_statx,
            [
                Word::from(dir),
                name.as_ptr() as usize as Word,
                Word::from(flags),
                Word::from(mask),
                (&raw mut found) as usize as Word,
                0,
            ],
        )
    };
    if read < 0 {
        return Err(failed("statx", read));
    }
    let written = STATX_TYPE | STATX_INO;
    let kind = libc::mode_t::from(found.stx_mode) & libc::S_IFMT;
    if read != 0 || found.stx_mask & written != written || kind == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`statx` returned {read} and wrote no file type and inode"),
        ));
    }
    Ok(Seen {
        kind,
        device: (found.stx_dev_major, found.stx_dev_minor),
        inode: found.stx_ino,
        mount: (found.stx_mask & STATX_MNT_ID != 0).then_some(found.stx_mnt_id),
    })
}

/// `identifies` checks that descriptor `number` and the entry at
/// `dir`/`name` have the same device and inode and that the entry passes
/// the `root` check. For `Some(root)`, `identifies` requires matching
/// mount IDs when both are available and matching devices otherwise. The
/// name lookup inspects the final symlink itself. The check reads the
/// status of both and leaves the ownership of `number` as it is.
///
/// # Errors
///
/// `identifies` returns the error of either status call, and
/// `InvalidData` when the name stands on another mount than `root` or
/// the two calls identify different files.
pub(crate) fn identifies(
    number: RawFd,
    dir: RawFd,
    name: &CStr,
    root: Option<&Seen>,
) -> io::Result<()> {
    let found = seen(number, c"", libc::AT_EMPTY_PATH)?;
    let named = seen(dir, name, libc::AT_SYMLINK_NOFOLLOW)?;
    let crossed = root.is_some_and(|root| match (root.mount, named.mount) {
        (Some(held), Some(reached)) => held != reached,
        _ => root.device != named.device,
    });
    if crossed {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the name {name:?} stands on another mount than the held `/proc`"),
        ));
    }
    if (found.device, found.inode) != (named.device, named.inode) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "the open of {name:?} returned {number}, which is another file than the \
                 name gives"
            ),
        ));
    }
    Ok(())
}

/// `adopted` owns the descriptor an open returned as `result`, once
/// [`returned`] admits it as a descriptor number: the returned `File`
/// closes it on drop. A failed open and a result of 0 own nothing.
/// `EBADF` from `F_GETFD` identifies a closed descriptor. `adopted` closes
/// the descriptor when `F_GETFD` returns `-1` with an `errno` other than `EBADF`.
/// [`returned`] reads a negative `result` against the calling thread's `errno`, so the caller passes `result` to `adopted` before any other call sets `errno`.
///
/// # Safety
///
/// `result` must be the value `raw` returned for a system call, named by
/// `call`, that opens a descriptor, with no other use of that value
/// between the call and this one, so that a positive `result` the kernel
/// gave is a new descriptor with no other owner.
pub(crate) unsafe fn adopted(call: &str, result: libc::c_long) -> io::Result<File> {
    let number = returned(call, result)?;
    let words = [Word::from(number), Word::from(libc::F_GETFD), 0, 0, 0, 0];
    // SAFETY: `fcntl` takes the number and `F_GETFD` by value.
    let flags = unsafe { raw(libc::SYS_fcntl, words) };
    if flags < 0 {
        let error = failed("fcntl", flags);
        if error.raw_os_error() != Some(libc::EBADF) {
            // SAFETY: `close` takes the number by value. The caller's
            // contract makes `number` the descriptor the open returned, and
            // a probe error other than `EBADF` leaves the descriptor's
            // status unknown.
            let _closed = unsafe { raw(libc::SYS_close, [Word::from(number), 0, 0, 0, 0, 0]) };
        }
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`{call}` returned {number}, which names no open descriptor: {error}"),
        ));
    }
    // SAFETY: the caller's contract makes `number` the descriptor the
    // open returned, which this value alone owns where the kernel
    // answered the open. Where another party answered in the kernel's
    // place with a number the process already holds, this value owns and
    // closes that descriptor; the module states that limit.
    Ok(unsafe { File::from_raw_fd(number) })
}

/// `record` opens `name` beneath `root` once, with `O_NONBLOCK` so that a FIFO opens
/// without a writer, and returns the bytes and the device of a regular file
/// for which `fstatfs` reports the process file system's type, provided
/// the file contains at most `limit` bytes. It returns `InvalidData` if
/// `fstatfs` reports another type, for a file of another kind, or if the
/// read reaches `limit + 1` bytes. [`opened`] returns a `File` that owns
/// the resulting descriptor.
/// `record` returns `InvalidData` if a `read` count exceeds the 4096-byte buffer of [`bounded`] or the accumulated byte count exceeds `limit`.
pub(crate) fn record(root: &File, name: &Path, limit: u64) -> io::Result<Record> {
    let name = CString::new(name.as_os_str().as_bytes())?;
    let held = seen(root.as_raw_fd(), c"", libc::AT_EMPTY_PATH)?;
    seen(root.as_raw_fd(), &name, libc::AT_SYMLINK_NOFOLLOW)?;
    let read = opened(root, &name)?;
    identifies(read.as_raw_fd(), root.as_raw_fd(), &name, Some(&held))?;
    let device = regular(read.as_raw_fd())?;
    in_proc(read.as_raw_fd())?;
    let bytes = bounded(read.as_fd(), limit)?;
    Ok(Record { bytes, device })
}

pub(crate) const ROOT_FLAGS: libc::c_int =
    libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// `proc_root` opens `/proc` as a path, owns the descriptor of the open
/// at once, and returns it once [`identifies`] reads it as the file the
/// name gives, a directory, on the process file system. Each refusal
/// behind the open leaves that descriptor closed.
pub(crate) fn proc_root() -> io::Result<File> {
    const PROC: &CStr = c"/proc";
    seen(libc::AT_FDCWD, PROC, libc::AT_SYMLINK_NOFOLLOW)?;
    // SAFETY: The `/proc` C string remains valid throughout `openat`.
    let fd = unsafe {
        raw(
            libc::SYS_openat,
            [
                Word::from(libc::AT_FDCWD),
                PROC.as_ptr() as usize as Word,
                Word::from(ROOT_FLAGS),
                0,
                0,
                0,
            ],
        )
    };
    // SAFETY: `fd` is the value `raw` returned for the `openat` above, and
    // no call has used it since.
    let root = unsafe { adopted("openat", fd) }
        .map_err(|error| io::Error::new(error.kind(), format!("open `/proc`: {error}")))?;
    identifies(root.as_raw_fd(), libc::AT_FDCWD, PROC, None)?;
    if kind(root.as_raw_fd())?.0 != libc::S_IFDIR {
        let fd = root.as_raw_fd();
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the open of `/proc` returned {fd}, which is no directory"),
        ));
    }
    in_proc(root.as_raw_fd())?;
    Ok(root)
}

/// Record names resolve beneath the held root. Resolution fails on procfs
/// magic links and on mount points, including bind mounts.
pub(crate) const CONFINED: u64 =
    libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS | libc::RESOLVE_NO_XDEV;

/// `opened` resolves `name` beneath `root` under [`CONFINED`] and owns the
/// descriptor of the open. `O_NONBLOCK` lets a FIFO open without a
/// writer. `openat2` needs Linux 5.6 or later and fails with `ENOSYS` on
/// an earlier kernel.
pub(crate) fn opened(root: &File, name: &CStr) -> io::Result<File> {
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY;
    // SAFETY: All-zero bytes form a valid `open_how` because every field
    // has an integer type.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from((flags | libc::O_CLOEXEC).cast_unsigned());
    how.resolve = CONFINED;
    // SAFETY: `openat2` reads the NUL-terminated `name` and `how`, whose
    // size the fourth word gives; both live through the call. `root` keeps
    // its descriptor open across the call.
    let fd = unsafe {
        raw(
            libc::SYS_openat2,
            [
                Word::from(root.as_raw_fd()),
                name.as_ptr() as usize as Word,
                (&raw const how) as usize as Word,
                Word::try_from(size_of::<libc::open_how>()).map_err(io::Error::other)?,
                0,
                0,
            ],
        )
    };
    // SAFETY: `fd` is the value `raw` returned for the `openat2` above,
    // and no call has used it since.
    unsafe { adopted("openat2", fd) }
}

pub(crate) fn in_proc(fd: RawFd) -> io::Result<()> {
    // SAFETY: `statfs` holds integers alone, so all-zero bytes are a value
    // of it.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `fstatfs` takes `fd` by value and writes `found`, storage
    // for one `statfs`. The kernel returns `EBADF` for an unassigned
    // descriptor number.
    wrapped("fstatfs", || unsafe {
        libc::c_long::from(libc::fstatfs(fd, &raw mut found))
    })?;
    if i128::from(found.f_type) != i128::from(libc::PROC_SUPER_MAGIC) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the entry stands outside the process file system",
        ));
    }
    Ok(())
}

/// `kind` returns `(file type bits, device ID)` for the file at `fd`.
pub(crate) fn kind(fd: RawFd) -> io::Result<(libc::mode_t, u64)> {
    if fd < 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{fd} is no descriptor number"),
        ));
    }
    let found = seen(fd, c"", libc::AT_EMPTY_PATH)?;
    let (major, minor) = found.device;
    Ok((found.kind, libc::makedev(major, minor)))
}

/// `regular` returns the device ID of the regular file at `fd`, which `record`
/// stores as `Record::device`, and `InvalidData` for any other file type.
pub(crate) fn regular(fd: RawFd) -> io::Result<u64> {
    let (kind, device) = kind(fd)?;
    if kind != libc::S_IFREG {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the entry is no regular file",
        ));
    }
    Ok(device)
}

/// `bounded` returns `InvalidData` if the read of the file at `fd` reaches
/// `limit + 1` bytes. The read leaves `fd` open.
pub(crate) fn bounded(fd: BorrowedFd<'_>, limit: u64) -> io::Result<Vec<u8>> {
    let most = usize::try_from(limit.saturating_add(1)).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    let mut block = [0_u8; 4096];
    while bytes.len() < most {
        let room = block.len().min(most - bytes.len());
        // SAFETY: `read` writes at most `room` bytes through the address
        // of `block`, which holds that many and lives through the call.
        // `fd` borrows a descriptor that stays open for the borrow, so
        // every `read` uses the same open file description.
        let read = unsafe {
            raw(
                libc::SYS_read,
                [
                    Word::from(fd.as_raw_fd()),
                    block.as_mut_ptr() as usize as Word,
                    Word::try_from(room).map_err(io::Error::other)?,
                    0,
                    0,
                    0,
                ],
            )
        };
        let Ok(read) = usize::try_from(read) else {
            let error = failed("read", read);
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        };
        if read == 0 {
            break;
        }
        let taken = block.get(..read).ok_or_else(|| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("a read of {room} bytes returned {read}"),
            )
        })?;
        bytes.extend_from_slice(taken);
    }
    if u64::try_from(bytes.len()).map_or(true, |read| read > limit) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the entry is longer than {limit} bytes"),
        ));
    }
    Ok(bytes)
}

/// Linux places generic `fdinfo` fields before file-type-specific fields;
/// `lock:` lines appear when the file has reportable locks.
pub(crate) const GENERIC: [&str; 5] = ["pos:\t", "flags:\t", "mnt_id:\t", "ino:\t", "lock:\t"];

pub(crate) fn names_pid(info: &str, pid: libc::pid_t) -> bool {
    let wanted = format!("Pid:\t{pid}");
    let first = info
        .lines()
        .find(|line| !GENERIC.iter().any(|key| line.starts_with(key)));
    first == Some(wanted.as_str())
        && info.lines().filter(|line| line.starts_with("Pid:")).count() == 1
}

/// `proc_numbers_caller` checks that `/proc` uses the caller's PID
/// namespace.
pub(crate) fn proc_numbers_caller(root: &File) -> io::Result<u64> {
    let status = Path::new("thread-self/status");
    let read = record(root, status, STATUS_LIMIT).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("read the caller's status in `/proc`: {error}"),
        )
    })?;
    numbers_caller(&read)
}

fn numbers_caller(read: &Record) -> io::Result<u64> {
    let status = String::from_utf8_lossy(&read.bytes);
    let own = std::process::id();
    if in_own_namespace(&status, own) {
        return Ok(read.device);
    }
    let lines: Vec<&str> = status
        .lines()
        .filter(|line| line.starts_with("Tgid:") || line.starts_with("NStgid:"))
        .collect();
    Err(io::Error::new(
        io::ErrorKind::InvalidData,
        format!(
            "`/proc` numbers processes in another PID namespace than that of \
             process {own}: its status holds {lines:?}"
        ),
    ))
}

pub(crate) fn in_own_namespace(status: &str, own: u32) -> bool {
    let lines: Vec<&str> = status
        .lines()
        .filter(|line| line.starts_with("Tgid:") || line.starts_with("NStgid:"))
        .collect();
    let tgid = format!("Tgid:\t{own}");
    lines == [tgid.clone(), format!("NStgid:\t{own}")] || lines == [tgid]
}
