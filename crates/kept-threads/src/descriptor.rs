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
//! process descriptor can remain unowned in the caller. The number an
//! open of `/proc` or of a record returned remains open and unowned the
//! same way where that number fails its own checks: 0, a file of another
//! kind, a file outside the process file system, or a read past the
//! bound. A record that passed those checks is closed behind the check of
//! its content, pass or refusal, so a refusal of the PID namespace, of
//! the `Pid:` line or of the parent leaves no record open.
//!
//! The checks show what the value names and do not show that it is new: a
//! positive value that the process already held as a process descriptor
//! of the same process passes every check. The ownership of a returned
//! descriptor rests on no code of the process, the caller included,
//! holding one for that process at the call while another party answers
//! `pidfd_open` in the kernel's place.
//!
//! The checks rest on two premises they do not establish. `/proc` is the
//! kernel's process file system: the type `fstatfs` reports does not
//! authenticate a mount. And the kernel itself answers the calls the
//! checks make (the opens, `fstat`, `fstatfs`, `read`, `waitid`): the
//! module refuses 0 from an open, a status call that wrote nothing and a
//! read longer than it asked for, and trusts every other answer.
//!
//! The lookups need `openat2` (Linux 5.6) and the wait through the value
//! Linux 5.4. The module builds for 64-bit Linux.

use std::ffi::CString;
use std::fs::File;
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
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
/// - `InvalidData` for 0 from `pidfd_open`, `InvalidInput` for an ID of 0
///   or above `pid_t`'s range, for which `pidfd_open` is not called, and
///   each failed check's error, which leaves the value open and unowned.
pub fn of_child(child: u32) -> io::Result<OwnedFd> {
    let (root, numbered) = numbered_proc()?;
    open_descriptor(child, &root, numbered)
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
    let (root, numbered) = numbered_proc()?;
    let (fd, _) = named(process, &root, numbered)?;
    // SAFETY: `named` just read `fd`, in this thread's descriptor table, as
    // an open process descriptor of the process that holds `process`.
    // Where the kernel answered the `pidfd_open`, `fd` is the new
    // descriptor of that call, which this value alone owns. Where a
    // seccomp filter or a tracer answered in the kernel's place, `fd`
    // passed the check because the process already held, at that number, a
    // process descriptor of that same process. The check does not detect
    // that case; the ownership of `fd` rests on no code of the process
    // holding such a descriptor at the call.
    Ok(unsafe { OwnedFd::from_raw_fd(fd) })
}

/// Checks that `/proc` is the process file system and numbers processes
/// in the caller's PID namespace, the check [`of_child`] and
/// [`of_process`] make ahead of their `pidfd_open`. Callers can run
/// `check_proc` before starting the target process.
///
/// # Errors
///
/// Opening `/proc` or reading `thread-self/status` can fail, and a `/proc`
/// of another PID namespace gives `InvalidData`. Each error keeps its
/// kind, carries no OS error code and begins ``check `/proc`: ``.
pub fn check_proc() -> io::Result<()> {
    numbered_proc().map(drop)
}

pub(crate) type Word = libc::c_long;

/// # Safety
///
/// The caller must satisfy the argument requirements for system call
/// `number`.
pub(crate) unsafe fn raw(number: libc::c_long, words: [Word; 6]) -> libc::c_long {
    let [first, second, third, fourth, fifth, sixth] = words;
    // SAFETY: the caller's contract covers the words the call uses, and
    // the kernel ignores each word past the call's own arguments.
    unsafe { libc::syscall(number, first, second, third, fourth, fifth, sixth) }
}

/// A seccomp filter's `SECCOMP_RET_ERRNO` answer can return 0 for a call
/// that returns a descriptor number, and descriptor 0 can be one the
/// process already holds, so `returned` rejects 0.
pub(crate) fn returned(call: &str, result: libc::c_long) -> io::Result<RawFd> {
    if result < 0 {
        return Err(io::Error::last_os_error());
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
/// The error of [`proc_root`] or of [`proc_numbers_caller`], with its kind
/// and no OS error code, so that an OS error code in an error of
/// [`of_child`] or of [`of_process`] is `pidfd_open`'s own.
fn numbered_proc() -> io::Result<(File, u64)> {
    let checked = proc_root().and_then(|root| {
        let numbered = proc_numbers_caller(&root)?;
        Ok((root, numbered))
    });
    checked.map_err(|error| io::Error::new(error.kind(), format!("check `/proc`: {error}")))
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
    // that same process, opened since `child` was created. The caller
    // holds `child` from its creation to this call, so that case needs
    // other code of the process to open a process descriptor for a child
    // whose start has not returned to its owner. The check does not detect
    // that case; the ownership of `fd` rests on no code doing so.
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
    let waited = unsafe { libc::waitid(libc::P_PIDFD, id, &raw mut state, options) };
    if waited != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(state.si_signo)
}

pub(crate) const UNWRITTEN: libc::c_int = -1;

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
    let shown = shows_process(&read, fd, pid, numbered);
    read.close();
    shown
}

fn shows_process(read: &Unowned, fd: RawFd, pid: libc::pid_t, numbered: u64) -> io::Result<()> {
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
    let shown = shows_parent(&read, fd, pid, numbered);
    read.close();
    shown
}

fn shows_parent(read: &Unowned, fd: RawFd, pid: libc::pid_t, numbered: u64) -> io::Result<()> {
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

/// `Unowned` holds a record's bytes and device with the raw descriptor
/// number used to read them. Dropping an `Unowned` leaves that number open.
pub(crate) struct Unowned {
    number: RawFd,
    pub(crate) bytes: Vec<u8>,
    pub(crate) device: u64,
}

impl Unowned {
    /// `record` has already validated the descriptor, so a caller closes
    /// it behind a refusal of the record's content as behind a pass.
    pub(crate) fn close(self) {
        // SAFETY: `OwnedFd::from_raw_fd` requires `number` to be an open
        // descriptor that this value alone owns. `record` successfully
        // called `fstat` and `fstatfs` on `number` and read the record
        // through it. Soundness requires `opened` to transfer exclusive
        // ownership of the descriptor to `record` and that ownership to
        // persist until `close`.
        drop(unsafe { OwnedFd::from_raw_fd(self.number) });
    }
}

/// `record` opens `name` beneath `root` once, with `O_NONBLOCK` so that a FIFO opens
/// without a writer, and returns the bytes and the device of a regular file
/// for which `fstatfs` reports the process file system's type, provided
/// the file contains at most `limit` bytes. It returns `InvalidData` if
/// `fstatfs` reports another type, for a file of another kind, or if the
/// read reaches `limit + 1` bytes. Each such error leaves the raw
/// descriptor open.
pub(crate) fn record(root: &File, name: &Path, limit: u64) -> io::Result<Unowned> {
    let number = opened(root, name)?;
    let device = regular(number)?;
    in_proc(number)?;
    let bytes = bounded(number, limit)?;
    Ok(Unowned {
        number,
        bytes,
        device,
    })
}

pub(crate) const ROOT_FLAGS: libc::c_int =
    libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;

/// `proc_root` transfers the `/proc` descriptor into a `File` after both
/// checks succeed. Each failed check leaves the raw descriptor open.
pub(crate) fn proc_root() -> io::Result<File> {
    // SAFETY: The `/proc` C string remains valid throughout `openat`.
    let fd = unsafe {
        raw(
            libc::SYS_openat,
            [
                Word::from(libc::AT_FDCWD),
                c"/proc".as_ptr() as usize as Word,
                Word::from(ROOT_FLAGS),
                0,
                0,
                0,
            ],
        )
    };
    let fd = returned("openat", fd)
        .map_err(|error| io::Error::new(error.kind(), format!("open `/proc`: {error}")))?;
    if kind(fd)?.0 != libc::S_IFDIR {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the open of `/proc` returned {fd}, which is no directory"),
        ));
    }
    in_proc(fd)?;
    // SAFETY: `openat` must transfer exclusive ownership of an open `fd` to
    // `proc_root` for `File::from_raw_fd` to take ownership.
    Ok(unsafe { File::from_raw_fd(fd) })
}

/// Record names resolve beneath the held root. Resolution fails on procfs
/// magic links and on mount points, including bind mounts.
pub(crate) const CONFINED: u64 =
    libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS | libc::RESOLVE_NO_XDEV;

/// `opened` resolves `name` beneath `root` under [`CONFINED`]. `O_NONBLOCK`
/// lets a FIFO open without a writer. `openat2` needs Linux 5.6 or later
/// and fails with `ENOSYS` on an earlier kernel.
pub(crate) fn opened(root: &File, name: &Path) -> io::Result<RawFd> {
    let name = CString::new(name.as_os_str().as_bytes())?;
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
    returned("openat2", fd)
}

/// `in_proc` returns `InvalidData` unless `fstatfs` reports
/// `PROC_SUPER_MAGIC` as the file-system type of the file at `fd`. If
/// `fstatfs` fails, `in_proc` returns `io::Error::last_os_error()`.
pub(crate) fn in_proc(fd: RawFd) -> io::Result<()> {
    // SAFETY: `statfs` holds integers alone, so all-zero bytes are a value
    // of it.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `fstatfs` takes `fd` by value and writes `found`, storage
    // for one `statfs`. The kernel returns `EBADF` for an unassigned
    // descriptor number.
    let read = unsafe { libc::fstatfs(fd, &raw mut found) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    if i128::from(found.f_type) != i128::from(libc::PROC_SUPER_MAGIC) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the entry stands outside the process file system",
        ));
    }
    Ok(())
}

pub(crate) fn kind(fd: RawFd) -> io::Result<(libc::mode_t, u64)> {
    // SAFETY: `stat` holds integers alone, so all-zero bytes are a value
    // of it.
    let mut found: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fstat` takes `fd` by value and writes `found`, storage for
    // one `stat`. The kernel returns `EBADF` for an unassigned descriptor
    // number.
    let read = unsafe { libc::fstat(fd, &raw mut found) };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((found.st_mode & libc::S_IFMT, found.st_dev))
}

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
pub(crate) fn bounded(fd: RawFd, limit: u64) -> io::Result<Vec<u8>> {
    let most = usize::try_from(limit.saturating_add(1)).map_err(io::Error::other)?;
    let mut bytes = Vec::new();
    let mut block = [0_u8; 4096];
    while bytes.len() < most {
        let room = block.len().min(most - bytes.len());
        // SAFETY: `read` writes at most `room` bytes to `block`, which
        // holds that many. The caller must keep `fd` open throughout
        // `bounded` so every `read` uses the same file.
        let read = unsafe {
            raw(
                libc::SYS_read,
                [
                    Word::from(fd),
                    block.as_mut_ptr() as usize as Word,
                    Word::try_from(room).map_err(io::Error::other)?,
                    0,
                    0,
                    0,
                ],
            )
        };
        let Ok(read) = usize::try_from(read) else {
            let error = io::Error::last_os_error();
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
/// namespace and closes the status record on both outcomes.
pub(crate) fn proc_numbers_caller(root: &File) -> io::Result<u64> {
    let status = Path::new("thread-self/status");
    let read = record(root, status, STATUS_LIMIT).map_err(|error| {
        io::Error::new(
            error.kind(),
            format!("read the caller's status in `/proc`: {error}"),
        )
    })?;
    let numbered = numbers_caller(&read);
    read.close();
    numbered
}

fn numbers_caller(read: &Unowned) -> io::Result<u64> {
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
