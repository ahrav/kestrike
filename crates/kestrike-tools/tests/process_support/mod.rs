//! Process records and held processes for the cases of the library's and the tools' test executables.
//!
//! A case reads a marker its stand-in wrote through [`marker`], which opens the file once without
//! blocking, requires a regular file and bounds its size. It names a process it may signal by a
//! [`Pinned`], a pidfd: one opened on a child the case holds unreaped, one that a child opened on itself
//! and handed over, or one opened on a published id and confirmed by the case's token in that process's
//! environment. A signal through the pidfd reaches
//! that process alone, even if the kernel reassigns its PID. A case polls a child it holds
//! unreaped through [`report`], which makes one nonblocking `waitid` call and returns `None` when
//! `waitid` succeeds with no report. [`own_leg`] runs a case in a leg of its own, whose end ends and
//! collects every process that the case started.

#![cfg(target_os = "linux")]

use std::ffi::{CStr, OsStr};
use std::fs;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::net::UnixDatagram;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

/// [`marker`] accepts at most `MARKER_BOUND` bytes and reads up to one extra byte to detect oversized
/// markers.
const MARKER_BOUND: u64 = 64 * 1024;

/// How long [`Pinned::carrying`] reads a living process's environment again while its token is absent.
const TOKEN_WAIT: Duration = Duration::from_secs(2);

/// One `/proc/<pid>/stat` record: the id, the state letter, the parent, the process group and the start
/// time in clock ticks since boot.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Stat {
    pub(crate) pid: libc::pid_t,
    pub(crate) state: u8,
    pub(crate) parent: libc::pid_t,
    pub(crate) group: libc::pid_t,
    pub(crate) start: u64,
}

impl Stat {
    /// The id ends at the first space and the command name at the last `)`, since a name can hold
    /// spaces, parentheses and bytes outside UTF-8. The fields behind the name are ASCII.
    pub(crate) fn parsed(record: &[u8]) -> Option<Self> {
        let space = record.iter().position(|&byte| byte == b' ')?;
        let close = record.iter().rposition(|&byte| byte == b')')?;
        let pid = std::str::from_utf8(&record[..space]).ok()?.parse().ok()?;
        let fields = std::str::from_utf8(&record[close + 1..]).ok()?;
        let fields: Vec<&str> = fields.split_whitespace().collect();
        let [state] = fields.first()?.as_bytes() else {
            return None;
        };
        Some(Self {
            pid,
            state: *state,
            parent: fields.get(1)?.parse().ok()?,
            group: fields.get(2)?.parse().ok()?,
            start: fields.get(19)?.parse().ok()?,
        })
    }

    /// `read` is the record of `pid`, or `None` where no process has that id.
    ///
    /// # Errors
    ///
    /// The read fails other than for an absent process, the record does not parse, or it names
    /// another id than `pid`.
    pub(crate) fn read(pid: libc::pid_t) -> io::Result<Option<Self>> {
        let path = format!("/proc/{pid}/stat");
        let refused = || {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("{path} holds no stat record of {pid}"),
            )
        };
        match fs::read(&path) {
            Ok(record) => match Self::parsed(&record) {
                Some(stat) if stat.pid == pid => Ok(Some(stat)),
                _ => Err(refused()),
            },
            Err(error) if matches!(error.raw_os_error(), Some(libc::ENOENT | libc::ESRCH)) => {
                Ok(None)
            }
            Err(error) => Err(io::Error::new(error.kind(), format!("{path}: {error}"))),
        }
    }
}

/// `marker` opens the stand-in's file once with `O_NONBLOCK`; `O_NOFOLLOW` rejects a symlink in the
/// final component of `path`. `marker` checks that the opened file is regular, then reads up to
/// `MARKER_BOUND + 1` bytes to detect an oversized marker.
///
/// # Errors
///
/// The open or the read fails, the opened file is not regular, or it holds more than `MARKER_BOUND`
/// bytes.
pub(crate) fn marker(path: &Path) -> io::Result<Vec<u8>> {
    let refused = |what: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{} {what}", path.display()),
        )
    };
    let file = fs::OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW)
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(refused("is no regular file"));
    }
    let mut bytes = Vec::new();
    file.take(MARKER_BOUND + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > MARKER_BOUND {
        return Err(refused("holds more than a marker's bound"));
    }
    Ok(bytes)
}

/// `records` parses each nonempty line of the marker at `path` as a stat record.
///
/// # Errors
///
/// `records` propagates [`marker`] errors and returns `InvalidData` if a nonempty line fails to parse.
pub(crate) fn records(path: &Path) -> io::Result<Vec<Stat>> {
    marker(path)?
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty())
        .map(|line| {
            Stat::parsed(line).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{} holds a line that is no stat record", path.display()),
                )
            })
        })
        .collect()
}

/// `report` makes one `waitid` call for `id` with `options | WNOHANG` and returns the report's
/// code and status, or `None` when `waitid` succeeds with no report. For a child the caller does
/// not trace, `options` selects the state changes the call reports. A tracer can also receive a
/// `CLD_TRAPPED` report of its tracee, with or without `WSTOPPED` in `options`, so a caller that
/// waits for termination must check the report code for `CLD_EXITED`, `CLD_KILLED`, or
/// `CLD_DUMPED`.
///
/// Without `WNOWAIT` the call consumes each report it returns: a stop, trap or continue report as
/// well as an exit report, which reaps the caller's own child. With `WNOWAIT` the call leaves the
/// report unconsumed, so a later wait can return it.
///
/// `id` names the intended child only while that child stays unreaped. Once it is reaped, the
/// kernel can reassign `id` to another process. If that process is the caller's child or tracee,
/// `report` can return a report for that process, and without `WNOWAIT` it consumes that report.
///
/// # Errors
///
/// `report` propagates `waitid` errors, including `ECHILD` when `id` identifies neither a child
/// nor a tracee of the caller.
pub(crate) fn report(id: u32, options: libc::c_int) -> io::Result<Option<(i32, i32)>> {
    waitid(libc::P_PID, id, options)
}

/// The `waitid` call of [`report`] for the process that `id` names as an id of `kind`.
fn waitid(
    kind: libc::idtype_t,
    id: libc::id_t,
    options: libc::c_int,
) -> io::Result<Option<(i32, i32)>> {
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone; with
    // `WNOHANG` it leaves the process id 0 there while the child has nothing to report.
    let (found, pid, code, status) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(kind, id, &mut info, options | libc::WNOHANG);
        (found, info.si_pid(), info.si_code, info.si_status())
    };
    if found != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((pid != 0).then_some((code, status)))
}

/// A process held by a pidfd. Dropping it sends the process SIGKILL through the pidfd, unless
/// [`Pinned::released`] consumed it.
#[derive(Debug)]
pub(crate) struct Pinned {
    pub(crate) pid: libc::pid_t,
    held: OwnedFd,
    armed: bool,
}

/// Linux places these generic `fdinfo` fields ahead of a file type's own, and a pidfd's own first field
/// is its `Pid:` line.
const GENERIC: [&str; 5] = ["pos:\t", "flags:\t", "mnt_id:\t", "ino:\t", "lock:\t"];

/// Record names resolve beneath the held `/proc`, through no procfs magic link and across no mount
/// point.
const CONFINED: u64 = libc::RESOLVE_BENEATH | libc::RESOLVE_NO_MAGICLINKS | libc::RESOLVE_NO_XDEV;

/// The bounds of the caller's status record and of a descriptor's `fdinfo` record.
const STATUS_BOUND: u64 = 1 << 20;
const FDINFO_BOUND: u64 = 4 << 10;

/// `ENVIRON_BOUND` exceeds the 6 MiB that Linux admits for the argument and environment strings
/// of an `execve`.
const ENVIRON_BOUND: u64 = 8 << 20;

/// musl's `syscall` reads six operand words for every call. The kernel ignores each word past
/// the call's own arguments, and a caller passes zero there.
///
/// # Safety
///
/// The caller must supply each argument in the form `number` requires: a descriptor the caller holds
/// open across the call, a descriptor number the call only queries, a value such as `AT_FDCWD` or a
/// process ID, 0 for a null pointer that `number` reads as absent, or an address. Each address the
/// kernel reads or writes through, whether a word or an integer stored in memory the call reads, is an
/// integer the caller took from a pointer by `expose_provenance` or by an `as` cast, which exposes the
/// pointer's provenance as well. For each address, the caller must permit every read and write the
/// call performs through the original pointer. That memory, and each range the kernel reaches through
/// an address stored in it, stays valid for every access the call starts, including accesses after
/// `raw` returns. Each byte the call writes, a partial write on an error included, leaves each live
/// Rust value valid for its type. Where such a write changes a value that a safety invariant covers,
/// such as a length that unsafe code trusts, the invariant holds again before any code relies on it.
/// `number` names a call that either ends the process or returns at most once, to its caller on the
/// calling thread. A handler, callback or later kernel action that the call registers must be safe at
/// each time it runs. The call's effect must leave each descriptor, mapping and thread that Rust code
/// owns in the state its owner relies on, and each resource that Rust code borrows in the state its
/// owner and the borrow rely on.
pub(crate) unsafe fn raw(number: libc::c_long, words: [libc::c_long; 6]) -> libc::c_long {
    let [first, second, third, fourth, fifth, sixth] = words;
    // SAFETY: the caller's contract covers the words the call reads.
    unsafe { libc::syscall(number, first, second, third, fourth, fifth, sixth) }
}

type Identity = (libc::dev_t, libc::ino_t);

fn written(found: &libc::stat) -> io::Result<Identity> {
    if found.st_mode & libc::S_IFMT == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "the status call wrote no file type",
        ));
    }
    Ok((found.st_dev, found.st_ino))
}

fn identity(number: libc::c_int) -> io::Result<Identity> {
    // SAFETY: `stat` holds integers alone, so all-zero bytes are a value of it.
    let mut found: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fstat` writes `found`, storage for one `stat`, and reads `number` by value.
    if unsafe { libc::fstat(number, &raw mut found) } != 0 {
        return Err(io::Error::last_os_error());
    }
    written(&found)
}

/// A symlink in the last component of `name` gives its own device and inode.
fn looked_up(from: libc::c_int, name: &CStr) -> io::Result<Identity> {
    // SAFETY: `stat` holds integers alone, so all-zero bytes are a value of it.
    let mut found: libc::stat = unsafe { std::mem::zeroed() };
    // SAFETY: `fstatat` reads the NUL-terminated `name` and writes `found`, storage for one
    // `stat`; both live through the call.
    let read = unsafe {
        libc::fstatat(
            from,
            name.as_ptr(),
            &raw mut found,
            libc::AT_SYMLINK_NOFOLLOW,
        )
    };
    if read != 0 {
        return Err(io::Error::last_os_error());
    }
    written(&found)
}

/// `adopted` owns the positive descriptor an open returned as `returned`, ahead of every status
/// call on it: the returned `File` closes the descriptor when it drops, so a refusal of a later
/// check leaves no descriptor open.
///
/// A seccomp filter, a user-notification listener or a tracer can answer an open with 0 or with
/// the number of a descriptor the process already holds. `adopted` refuses 0 and neither owns
/// nor closes it. It owns a positive number as the kernel's answer, so a number such an answer
/// gives is closed with the `File`, whatever it names.
///
/// # Errors
///
/// `adopted` returns the open's OS error when `returned` is negative, and `InvalidData` for 0
/// and for a result outside the descriptor range.
///
/// # Safety
///
/// `returned` is the value [`raw`] gave for the open `call` names, with no other use of the
/// value between that call and this one.
unsafe fn adopted(call: &str, returned: libc::c_long) -> io::Result<fs::File> {
    if returned < 0 {
        return Err(io::Error::last_os_error());
    }
    let number = libc::c_int::try_from(returned)
        .ok()
        .filter(|number| *number > 0);
    let number = number.ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`{call}` returned {returned}, which is refused as a descriptor number"),
        )
    })?;
    let words = [number.into(), libc::F_GETFD.into(), 0, 0, 0, 0];
    // SAFETY: `fcntl` takes the number and `F_GETFD` by value.
    let flags = unsafe { raw(libc::SYS_fcntl, words) };
    if flags < 0 {
        let error = io::Error::last_os_error();
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`{call}` returned {number}, which names no open descriptor: {error}"),
        ));
    }
    // SAFETY: the caller's contract makes `number` the descriptor the open returned, which
    // this value alone owns where the kernel answered the open.
    Ok(unsafe { fs::File::from_raw_fd(number) })
}

/// `identifies` checks that the descriptor `number`, which the open `call` returned, and a
/// lookup of `name` from `from` give one device and inode. A descriptor the process already
/// holds for the same file passes the comparison. The check reads the status of both and
/// leaves the ownership of `number` as it is.
///
/// When `device` is given, `identifies` requires the file named by the descriptor to reside on
/// the held root's device. A bind mount of the same file system has the root's device and
/// passes this comparison.
///
/// # Errors
///
/// `InvalidData` for a number that stands on another device than `device` or that names
/// another file than `name`. A failed `fstat` or lookup returns its error kind.
fn identifies(
    call: &str,
    number: libc::c_int,
    from: libc::c_int,
    name: &CStr,
    device: Option<libc::dev_t>,
) -> io::Result<()> {
    let shown = name.to_string_lossy();
    let refused = |kind: io::ErrorKind, what: &str| {
        io::Error::new(
            kind,
            format!("`{call}` of {shown} returned {number}, which is refused: {what}"),
        )
    };
    let opened = identity(number)
        .map_err(|error| refused(error.kind(), &format!("its `fstat` failed: {error}")))?;
    if device.is_some_and(|device| device != opened.0) {
        return Err(refused(
            io::ErrorKind::InvalidData,
            "it stands on another device than the held root",
        ));
    }
    let named = looked_up(from, name).map_err(|error| {
        refused(
            error.kind(),
            &format!("the lookup of the name failed: {error}"),
        )
    })?;
    if opened != named {
        return Err(refused(
            io::ErrorKind::InvalidData,
            "it names another file than a lookup of that name",
        ));
    }
    Ok(())
}

/// `InvalidData` unless `fstatfs` reports the process file system for `file`.
fn in_proc(file: &fs::File) -> io::Result<()> {
    // SAFETY: `statfs` holds integers alone, so all-zero bytes are a value of it.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: `fstatfs` writes `found`, storage for one `statfs`, through an open descriptor.
    if unsafe { libc::fstatfs(file.as_raw_fd(), &raw mut found) } != 0 {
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

/// Opens `/proc` as a path and requires a directory of the process file system. The type
/// `fstatfs` reports does not authenticate the mount.
///
/// The `File` returned by [`adopted`] closes the `/proc` descriptor if [`identifies`], the
/// directory check or the file-system check fails.
fn proc_root() -> io::Result<fs::File> {
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    looked_up(libc::AT_FDCWD, c"/proc")?;
    // SAFETY: `openat` reads the NUL-terminated literal and takes its other words by value.
    let root = unsafe {
        raw(
            libc::SYS_openat,
            [
                libc::c_long::from(libc::AT_FDCWD),
                c"/proc".as_ptr() as usize as libc::c_long,
                libc::c_long::from(flags),
                0,
                0,
                0,
            ],
        )
    };
    // SAFETY: `root` is the value `raw` returned for the `openat` above, unused since.
    let root = unsafe { adopted("openat", root) }?;
    identifies("openat", root.as_raw_fd(), libc::AT_FDCWD, c"/proc", None)?;
    if !root.metadata()?.is_dir() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "/proc is no directory",
        ));
    }
    in_proc(&root)?;
    Ok(root)
}

/// Reads the record `name` beneath `root` under [`CONFINED`] and returns its bytes and its device:
/// a regular file of the process file system that holds at most `bound` bytes. `O_NONBLOCK` lets
/// a FIFO open without a writer. The `File` returned by [`adopted`] closes the record's
/// descriptor on each refusal behind the open.
fn proc_record(root: &fs::File, name: &str, bound: u64) -> io::Result<(Vec<u8>, u64)> {
    use std::os::unix::fs::MetadataExt;
    let refused =
        |what: &str| io::Error::new(io::ErrorKind::InvalidData, format!("/proc/{name} {what}"));
    let path = std::ffi::CString::new(name)?;
    let flags = libc::O_RDONLY | libc::O_NONBLOCK | libc::O_NOFOLLOW | libc::O_NOCTTY;
    // SAFETY: `open_how` holds integers alone, so all-zero bytes are a value of it.
    let mut how: libc::open_how = unsafe { std::mem::zeroed() };
    how.flags = u64::from((flags | libc::O_CLOEXEC).cast_unsigned());
    how.resolve = CONFINED;
    let size = libc::c_long::try_from(size_of::<libc::open_how>()).map_err(io::Error::other)?;
    let (device, _) = identity(root.as_raw_fd())?;
    looked_up(root.as_raw_fd(), &path)?;
    // SAFETY: `openat2` reads the NUL-terminated `path` and `how`, whose size the fourth word
    // gives; both live through the call, and `root` keeps its descriptor open across it.
    let file = unsafe {
        raw(
            libc::SYS_openat2,
            [
                libc::c_long::from(root.as_raw_fd()),
                path.as_ptr() as usize as libc::c_long,
                (&raw const how) as usize as libc::c_long,
                size,
                0,
                0,
            ],
        )
    };
    // SAFETY: `file` is the value `raw` returned for the `openat2` above, unused since.
    let file = unsafe { adopted("openat2", file) }?;
    identifies(
        "openat2",
        file.as_raw_fd(),
        root.as_raw_fd(),
        &path,
        Some(device),
    )?;
    let status = file.metadata()?;
    if !status.is_file() {
        return Err(refused("is no regular file"));
    }
    in_proc(&file)?;
    let mut bytes = Vec::new();
    file.take(bound + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > bound {
        return Err(refused("holds more than its bound"));
    }
    Ok((bytes, status.dev()))
}

/// Reads the caller's status beneath `root` and returns its device once the record numbers this
/// process in its own PID namespace.
fn own_namespace(root: &fs::File) -> io::Result<u64> {
    let own = std::process::id();
    let (status, device) = proc_record(root, "thread-self/status", STATUS_BOUND)?;
    let status = String::from_utf8_lossy(&status);
    let ids: Vec<&str> = status
        .lines()
        .filter(|line| line.starts_with("Tgid:") || line.starts_with("NStgid:"))
        .collect();
    let tgid = format!("Tgid:\t{own}");
    if ids != [tgid.as_str(), format!("NStgid:\t{own}").as_str()] && ids != [tgid.as_str()] {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("/proc numbers another PID namespace than that of the process {own}"),
        ));
    }
    Ok(device)
}

/// Whether `/proc` shows descriptor `opened` of this thread as a pidfd of the process that holds
/// `pid`: its `fdinfo`, read beneath `root`, stands on the device `device` of the caller's status,
/// its first field behind the generic ones is `Pid:` with that id, and it holds no other `Pid:`
/// line.
///
/// # Errors
///
/// The error of the record's read, which is `EXDEV` for a record on another mount.
fn shows(root: &fs::File, opened: libc::c_int, pid: libc::pid_t, device: u64) -> io::Result<bool> {
    let name = format!("thread-self/fdinfo/{opened}");
    let (info, stands) = proc_record(root, &name, FDINFO_BOUND)?;
    let info = String::from_utf8_lossy(&info);
    let first = info
        .lines()
        .find(|line| !GENERIC.iter().any(|key| line.starts_with(key)));
    let named = info.lines().filter(|line| line.starts_with("Pid:")).count();
    Ok(stands == device && first == Some(format!("Pid:\t{pid}").as_str()) && named == 1)
}

/// `opened` opens a pidfd for the process that holds `pid` and owns the value `pidfd_open` returns
/// once `/proc` shows `pid` for it ([`shows`]). Ahead of the open it holds `/proc` open and
/// requires that the caller's status there numbers this process in its own PID namespace. Both
/// records are read beneath that held `/proc`, across no mount point, as bounded regular files of
/// the process file system on one device. `opened` refuses 0 from `pidfd_open`. A value that
/// passes is owned though the process may have held it already: the check reads what the number
/// names, and does not show that it is new.
///
/// # Errors
///
/// `InvalidInput`, ahead of the open, for an id below 1. The `pidfd_open` error, the error of a
/// record's read, and `InvalidData` for a `/proc` of another PID namespace, for a value of 0 and
/// for one whose fdinfo names another id or none. A refused value stays open and unowned.
pub(crate) fn opened(pid: libc::pid_t) -> io::Result<OwnedFd> {
    opened_beneath(pid).map(|(_, held)| held)
}

fn opened_beneath(pid: libc::pid_t) -> io::Result<(fs::File, OwnedFd)> {
    names_one_process(pid)?;
    let root = proc_root()?;
    let device = own_namespace(&root)?;
    // SAFETY: `pidfd_open` takes both `pid` and its flags by value.
    let opened = unsafe {
        raw(
            libc::SYS_pidfd_open,
            [libc::c_long::from(pid), 0, 0, 0, 0, 0],
        )
    };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    let refused = |what: &str| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("`pidfd_open` returned {opened} for the process {pid}, {what}"),
        )
    };
    let opened = libc::c_int::try_from(opened).map_err(io::Error::other)?;
    if opened == 0 {
        return Err(refused("which is refused as a descriptor number"));
    }
    if !shows(&root, opened, pid, device)? {
        return Err(refused(
            "which /proc does not show as a pidfd of that process",
        ));
    }
    // SAFETY: `opened` is a descriptor of this thread's table that `/proc` shows as a pidfd of the
    // process that holds `pid`. Where the kernel answered the `pidfd_open` above, it is the new
    // descriptor of that call, and the result alone owns it.
    let held = unsafe { OwnedFd::from_raw_fd(opened) };
    Ok((root, held))
}

/// `InvalidInput` for an id below 1. `/proc` shows the id 0 for a pidfd whose process the reader's PID
/// namespace does not number.
fn names_one_process(pid: libc::pid_t) -> io::Result<()> {
    if pid < 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{pid} is no id of one process"),
        ));
    }
    Ok(())
}

/// Whether the process of the pidfd `held` has exited: the pidfd then polls readable.
fn exited(held: &OwnedFd) -> bool {
    let mut polled = libc::pollfd {
        fd: held.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    // SAFETY: `polled` is one initialized `pollfd` that outlives the call, and the count is 1.
    unsafe { libc::poll(&mut polled, 1, 0) == 1 }
}

/// [`Pinned::signal`] through the pidfd `held`.
fn signalled(held: &OwnedFd, signal: libc::c_int) -> io::Result<bool> {
    let words = [held.as_raw_fd().into(), signal.into(), 0, 0, 0, 0];
    // SAFETY: `pidfd_send_signal` with a null `siginfo` and zero flags sends `signal` to the
    // process that the pidfd `held` names.
    if unsafe { raw(libc::SYS_pidfd_send_signal, words) } == 0 {
        return Ok(true);
    }
    match io::Error::last_os_error() {
        error if error.raw_os_error() == Some(libc::ESRCH) => Ok(false),
        error => Err(error),
    }
}

impl Pinned {
    /// `child` pins a child the caller holds unreaped, whose id therefore names it alone.
    ///
    /// # Panics
    ///
    /// The pidfd cannot be opened.
    pub(crate) fn child(child: &Child) -> Self {
        Self::unreaped(child.id())
    }

    /// `unreaped` pins the child of this process that `id` names. The caller holds that child
    /// unreaped across the call, so the id names it alone.
    ///
    /// # Panics
    ///
    /// `unreaped` panics if `id` exceeds `pid_t::MAX` or `opened` returns `Err`.
    pub(crate) fn unreaped(id: u32) -> Self {
        let pid = libc::pid_t::try_from(id).expect("a process id fits pid_t");
        match opened(pid) {
            Ok(held) => Self {
                pid,
                held,
                armed: true,
            },
            Err(error) => panic!("the child {pid} is pinned: {error}"),
        }
    }

    /// `handed` pins the process `id` by `held`, a pidfd that the caller was given, and opens no
    /// process by the id. It makes the checks of [`opened`] on `held`: `/proc` numbers this process
    /// in its own PID namespace and shows `id` for the descriptor ([`shows`]).
    ///
    /// # Errors
    ///
    /// The error of a record's read, an error for an `id` that `pid_t` does not hold, `InvalidInput`
    /// for an `id` of 0, and `InvalidData` for a `/proc` of another PID namespace and for a `held`
    /// that is no pidfd or whose process has another id or is reaped. A refusal closes `held` and
    /// sends its process no signal.
    pub(crate) fn handed(id: u32, held: OwnedFd) -> io::Result<Self> {
        let pid = libc::pid_t::try_from(id).map_err(io::Error::other)?;
        names_one_process(pid)?;
        let root = proc_root()?;
        let device = own_namespace(&root)?;
        if !shows(&root, held.as_raw_fd(), pid, device)? {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                format!("/proc does not show the given descriptor as a pidfd of the process {pid}"),
            ));
        }
        Ok(Self {
            pid,
            held,
            armed: true,
        })
    }

    /// `carrying` returns
    /// the `Pinned` handle if an entry equals `name=value` and the pidfd then shows a process that has
    /// not exited. A process that lived across the read kept its id, so the environment read was its
    /// own. A living process inside `execve` shows an empty environment, so `carrying` reads again for
    /// up to [`TOKEN_WAIT`] while the entry is absent.
    ///
    /// # Errors
    ///
    /// `carrying` propagates the errors of [`opened`]. It returns `InvalidData` if the process has
    /// exited or the environment lacks `name=value` at the bound. On such a refusal, `carrying` closes
    /// the pidfd and the `/proc` descriptor. Only a successful `carrying` call returns a `Pinned`
    /// whose destructor sends `SIGKILL`.
    pub(crate) fn carrying(pid: libc::pid_t, name: &str, value: &OsStr) -> io::Result<Self> {
        let (root, held) = opened_beneath(pid)?;
        let refused = |what: &str| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the process {pid} {what}"),
            )
        };
        let token = [name.as_bytes(), b"=", value.as_bytes()].concat();
        let record = format!("{pid}/environ");
        let begun = Instant::now();
        loop {
            let environ = proc_record(&root, &record, ENVIRON_BOUND);
            if exited(&held) {
                return Err(refused("has exited"));
            }
            let (environ, _) = environ?;
            let carried = environ.split(|&byte| byte == 0).any(|entry| entry == token);
            if carried {
                return Ok(Self {
                    pid,
                    held,
                    armed: true,
                });
            }
            if begun.elapsed() >= TOKEN_WAIT {
                return Err(refused("is no process of this case: it carries no token"));
            }
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// `released` disarms the drop-time `SIGKILL` and closes the pidfd.
    pub(crate) fn released(mut self) {
        self.armed = false;
    }

    /// `wrote` reads `/proc/<pid>/stat` and returns whether it names the id, the start time, the parent
    /// and the group of `record` while the pidfd shows a process that has not exited. A process that
    /// lived across the read kept its id, so the record read was its own. Behind the process's end
    /// `wrote` reads nothing, since another process can have the id by then.
    ///
    /// # Errors
    ///
    /// `wrote` propagates the errors of [`Stat::read`].
    pub(crate) fn wrote(&self, record: &Stat) -> io::Result<bool> {
        if self.ended() {
            return Ok(false);
        }
        let live = Stat::read(self.pid)?;
        let same = |live: Stat| {
            (live.pid, live.start, live.parent, live.group)
                == (record.pid, record.start, record.parent, record.group)
        };
        Ok(!exited(&self.held) && live.is_some_and(same))
    }

    /// Whether the process has exited, reaped or not.
    pub(crate) fn ended(&self) -> bool {
        exited(&self.held)
    }

    /// `signal` sends `signal` to the process and returns whether a process took it. Signal 0 sends
    /// nothing and makes the same check. A reaped process gives `Ok(false)`.
    ///
    /// # Errors
    ///
    /// `signal` returns the send's error unless it is `ESRCH`.
    pub(crate) fn signal(&self, signal: libc::c_int) -> io::Result<bool> {
        signalled(&self.held, signal)
    }

    /// [`report`] for the process of the pidfd, whatever process has its number.
    ///
    /// # Errors
    ///
    /// The errors of [`report`].
    pub(crate) fn report(&self, options: libc::c_int) -> io::Result<Option<(i32, i32)>> {
        let pidfd = libc::id_t::try_from(self.held.as_raw_fd()).map_err(io::Error::other)?;
        waitid(libc::P_PIDFD, pidfd, options)
    }

    /// Whether the process is reaped. An exited process takes signal 0 until its parent's wait.
    ///
    /// # Panics
    ///
    /// The probe fails other than with `ESRCH`.
    pub(crate) fn reaped(&self) -> bool {
        !self
            .signal(0)
            .unwrap_or_else(|error| panic!("the process {} is probed: {error}", self.pid))
    }
}

impl std::os::fd::AsFd for Pinned {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.held.as_fd()
    }
}

impl Drop for Pinned {
    fn drop(&mut self) {
        if self.armed {
            let _ = self.signal(libc::SIGKILL);
        }
    }
}

/// One control message with room for two descriptors, as `sendmsg` reads it and `recvmsg` writes it:
/// the descriptors stand right behind the header. [`sent`] fills one place. The kernel rounds the
/// room for a message up to the header's alignment, so on a 64-bit target the room for one
/// descriptor takes two. [`received`] reads the second place as well, where the kernel installs a
/// descriptor that a sender adds.
#[repr(C)]
struct Rights {
    header: libc::cmsghdr,
    handles: [libc::c_int; 2],
}

impl Rights {
    /// The length that the header of a message with `count` descriptors states.
    const fn length(count: usize) -> usize {
        std::mem::offset_of!(Self, handles) + count * size_of::<libc::c_int>()
    }

    fn of(handle: libc::c_int) -> Self {
        // SAFETY: `Rights` holds integers alone, so all-zero bytes are a value of it.
        let mut rights: Self = unsafe { std::mem::zeroed() };
        rights.header.cmsg_len = Self::length(1) as _;
        rights.header.cmsg_level = libc::SOL_SOCKET;
        rights.header.cmsg_type = libc::SCM_RIGHTS;
        rights.handles[0] = handle;
        rights
    }

    /// A message of no byte with these rights. It points to them, so they stay in place through
    /// each call that takes it.
    fn message(&mut self) -> libc::msghdr {
        // SAFETY: `msghdr` holds integers and pointers alone, so all-zero bytes are a value of it.
        let mut message: libc::msghdr = unsafe { std::mem::zeroed() };
        message.msg_control = (&raw mut *self).cast();
        message.msg_controllen = size_of::<Self>() as _;
        message
    }
}

/// Opens a handle on the calling process and sends it over `socket`. A child calls `sent` between
/// fork and exec, where its own number names the child itself. `sent` makes the calls `getpid`,
/// `pidfd_open` and `sendmsg`, allocates nothing and takes no lock. The child's own copy of the
/// handle closes at its exec.
fn sent(socket: &UnixDatagram) -> io::Result<()> {
    // SAFETY: `getpid` has no precondition, and `pidfd_open` takes the id and its flags by value.
    let opened = unsafe { raw(libc::SYS_pidfd_open, [libc::getpid().into(), 0, 0, 0, 0, 0]) };
    let mut rights = Rights::of(libc::c_int::try_from(opened).unwrap_or(-1));
    if rights.handles[0] < 0 {
        return Err(io::Error::last_os_error());
    }
    let message = rights.message();
    // SAFETY: `sendmsg` reads `message` and `rights`, which both live through the call.
    if unsafe { libc::sendmsg(socket.as_raw_fd(), &raw const message, 0) } < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

/// Takes the handle that [`sent`] sent to the peer `socket`, and waits for none.
///
/// # Errors
///
/// The error of `recvmsg`, which is `EAGAIN` where nothing was sent, and `InvalidData` for a message
/// that is no descriptor alone: one with a byte or with another count of descriptors, and one that
/// was cut, as in a process that has too few numbers left for its descriptors. Each descriptor that
/// such a message brought is closed.
fn received(socket: &UnixDatagram) -> io::Result<OwnedFd> {
    let mut rights = Rights::of(-1);
    let mut message = rights.message();
    let flags = libc::MSG_CMSG_CLOEXEC | libc::MSG_DONTWAIT;
    // SAFETY: `recvmsg` writes `message` and at most the bytes of `rights`, which both live through
    // the call.
    let bytes = unsafe { libc::recvmsg(socket.as_raw_fd(), &raw mut message, flags) };
    if bytes < 0 {
        return Err(io::Error::last_os_error());
    }
    let (room, length): (usize, usize) = (message.msg_controllen as _, rights.header.cmsg_len as _);
    let kind = (rights.header.cmsg_level, rights.header.cmsg_type);
    let brought = match length.checked_sub(Rights::length(0)) {
        Some(places) if room >= length && kind == (libc::SOL_SOCKET, libc::SCM_RIGHTS) => {
            places / size_of::<libc::c_int>()
        }
        _ => 0,
    };
    let places = rights.handles.iter().take(brought);
    // SAFETY: the kernel's header states `brought` descriptors, and `recvmsg` made each of them in
    // this process and wrote it at its place. The value built from a place alone owns it.
    let mut handles: Vec<_> = places
        .map(|handle| unsafe { OwnedFd::from_raw_fd(*handle) })
        .collect();
    let cut = message.msg_flags & (libc::MSG_TRUNC | libc::MSG_CTRUNC) != 0;
    match (handles.pop(), handles.is_empty()) {
        (Some(handle), true) if bytes == 0 && !cut => Ok(handle),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the message is no handle alone: {brought} descriptors, cut: {cut}"),
        )),
    }
}

/// Makes the child of `command` open a handle on itself and send it ahead of its program, and
/// returns the socket from which [`received`] takes that handle once the program runs. Where the open
/// or the send fails, the child starts no program and the spawn returns that error. A child that is
/// killed ahead of its send gives no handle, and its spawn can still return it as a child.
fn handing_itself(command: &mut Command) -> UnixDatagram {
    let (socket, peer) = UnixDatagram::pair().expect("the socket pair is made");
    // SAFETY: between fork and exec the child calls `sent` alone, whose three system calls are
    // async-signal-safe, and which allocates nothing and takes no lock.
    unsafe { command.pre_exec(move || sent(&peer)) };
    socket
}

/// Starts `command` in a leg and returns the child with a pin by the handle that the child opened on
/// itself ([`handing_itself`]), so no process is opened by a number.
///
/// The spawn waits with no bound for a child that stands still ahead of its program, and a start that
/// fails behind its spawn leaves the child as it is. The leg's bound ends the one and the leg's end the
/// other ([`own_leg`]).
///
/// # Errors
///
/// The spawn's error. Behind the spawn, the error of [`received`] or of [`Pinned::handed`].
///
/// # Panics
///
/// The process is no leg.
pub(crate) fn started(command: Command) -> io::Result<(Child, Pinned)> {
    let part = std::env::var(LEG).unwrap_or_default();
    assert!(
        part.starts_with("leg "),
        "a case that starts a process opens with `own_leg!`"
    );
    spawned(command)
}

/// [`started`] for a start in any process.
fn spawned(mut command: Command) -> io::Result<(Child, Pinned)> {
    let socket = handing_itself(&mut command);
    let child = command.spawn()?;
    let pin = received(&socket).and_then(|handle| Pinned::handed(child.id(), handle))?;
    Ok((child, pin))
}

/// Runs the rest of a case in a leg of its own, once for each row, and gives the row there. It stands
/// first in each case that starts a process or that puts a filter on its thread.
///
/// A leg is two processes of the test executable. Its keeper ([`keeps`]) leads a session and is the
/// child subreaper of all that is started below it. The keeper's one child runs the case with the row.
/// The keeper waits for that child alone until it has ended or the leg's bound has come. Then it kills
/// each child that it has and collects what has ended, again and again until the kernel gives it no
/// child. A process whose parent ends becomes the keeper's child, so none is left behind.
///
/// Two things follow for the case:
/// - Nothing else waits for its children. An orphan of theirs keeps its number until the leg's end. So
///   the number of a child that the case holds unreaped, or of an orphan, names that process alone, and
///   a standard wait or kill is sound.
/// - It needs no teardown. However it ends, no process that it started is behind its leg, and [`leg`]
///   looks for one.
///
/// A subreaper needs no privilege. A process namespace needs a user namespace and a control group needs
/// a delegated one, and a host may refuse both. What a leg does not hold:
/// - a process that a service manager starts for the case;
/// - a process that the keeper may not signal. The keeper then fails at ten seconds;
/// - anything, where the keeper itself is killed from outside. The parent's look at the session then
///   fails the case;
/// - the time behind a kill of the whole test process: its legs run on, to their bound of 600 s at most.
macro_rules! own_leg {
    () => {
        $crate::process_support::own_leg!("case")
    };
    ($($row:expr),+ $(,)?) => {
        match $crate::process_support::leg(&[$($row),+]) {
            Some(row) => row,
            None => return,
        }
    };
}
pub(crate) use own_leg;

/// The environment variable that tells a process its part in a leg: `leg ROW` for the leg itself, and
/// for its keeper the leg's bound as nanoseconds of [`clock`] in the place of `leg`.
const LEG: &str = "KESTRIKE_TEST_LEG";

/// The bound of a leg. A case's own limits stand far below it.
const LEG_BOUND: Duration = Duration::from_secs(600);

/// How long behind a leg's bound its keeper may take to collect what it killed.
const COLLECTED: Duration = Duration::from_secs(10);

/// The host's monotonic clock, which a leg's keeper and its parent read alike, so that one bound holds
/// for both.
fn clock() -> Duration {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: `clock_gettime` writes `now`, storage for one `timespec`, which outlives the call.
    let read = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &raw mut now) };
    assert_eq!(read, 0, "the clock reads: {}", io::Error::last_os_error());
    let seconds = u64::try_from(now.tv_sec).expect("the clock is positive");
    Duration::new(seconds, now.tv_nsec.try_into().expect("a part of a second"))
}

/// The ids of the processes that `/proc` lists.
fn processes() -> Vec<libc::pid_t> {
    fs::read_dir("/proc")
        .expect("`/proc` opens")
        .map(|entry| entry.expect("`/proc` lists its entries").file_name())
        .filter_map(|name| name.to_str()?.parse().ok())
        .collect()
}

/// The session of the process `pid`, or `None` where no process has that id. A session whose leader
/// stands outside the caller's process namespace reads 0.
fn session(pid: libc::pid_t) -> Option<libc::pid_t> {
    // SAFETY: `getsid` takes the id by value and touches no memory.
    let session = unsafe { libc::getsid(pid) };
    let gone = io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH);
    assert!(session >= 0 || gone, "the session of {pid} is read");
    (session >= 0).then_some(session)
}

/// The processes of the session `of`.
fn members(of: libc::pid_t) -> Vec<libc::pid_t> {
    let mut members = processes();
    members.retain(|&pid| session(pid) == Some(of));
    members
}

/// Whether a leg passes: its keeper exits with 0, the harness's line of one passed case stands on
/// standard output, and no process of the keeper's session is left.
fn passed(ended: &io::Result<Option<(i32, i32)>>, out: &str, left: &[libc::pid_t]) -> bool {
    matches!(ended, Ok(Some((libc::CLD_EXITED, 0))))
        && out.contains("test result: ok. 1 passed;")
        && left.is_empty()
}

/// The function of [`own_leg`]. In a leg it returns the leg's row. Otherwise it returns `None`, in the
/// test process behind the legs of all `rows` and in a keeper behind its leg. The test process repeats
/// what each leg wrote to standard error, such as the words of a part that a host did not let run.
///
/// # Panics
///
/// In the test process, unless each leg passes ([`passed`]).
pub(crate) fn leg(rows: &[&str]) -> Option<String> {
    let part = std::env::var(LEG).ok();
    match part.as_deref().and_then(|part| part.split_once(' ')) {
        Some(("leg", row)) => return Some(row.to_owned()),
        Some((bound, row)) => {
            let bound = bound.parse().expect("a keeper's bound is a number");
            keeps(row, Duration::from_nanos(bound));
        }
        None => {
            for row in rows {
                let (ended, [out, err], left) = kept(row, LEG_BOUND);
                assert!(
                    passed(&ended, &out, &left),
                    "the leg {row:?}: its keeper ended with {ended:?} and left the processes {left:?}\n{out}\n{err}"
                );
                eprint!("{err}");
            }
        }
    }
    None
}

/// The calling case once more in a process of its own, with `part` for [`leg`]. The test harness gives
/// a case's thread the case's name.
fn again(part: &str) -> Command {
    let case = std::thread::current();
    let case = case.name().expect("a case's thread has the case's name");
    let mut again = Command::new(std::env::current_exe().expect("the test executable has a path"));
    again
        .args(["--exact", case, "--nocapture", "--test-threads=1"])
        .env(LEG, part);
    again
}

/// The report of a keeper's end, what its standard output and its standard error held, and the processes
/// of its session that were left.
type Kept = (
    io::Result<Option<(i32, i32)>>,
    [String; 2],
    Vec<libc::pid_t>,
);

/// Runs the calling case as the leg `row` under a keeper, with the bound `within`.
///
/// Other cases share the calling process, so the keeper is held, polled and collected through its
/// handle. The streams go to files in memory: a read of them waits for nobody. The session is looked
/// for while the keeper is unreaped, so its number is the keeper's own. A keeper that leads no session,
/// or that runs on far behind the leg's bound, is a panic, and its pin then kills it.
fn kept(row: &str, within: Duration) -> Kept {
    let bound = clock() + within;
    let streams = ["standard output", "standard error"].map(|name| {
        let made = rustix::fs::memfd_create(name, rustix::fs::MemfdFlags::CLOEXEC);
        fs::File::from(made.expect("premise: a file in memory"))
    });
    let [out, err] = [&streams[0], &streams[1]].map(|stream| stream.try_clone().expect("a stream"));
    let mut keeper = again(&format!("{} {row}", bound.as_nanos()));
    keeper.stdin(Stdio::null()).stdout(out).stderr(err);
    let (_, pin) = spawned(keeper).expect("premise: the leg's keeper starts");
    while !pin.ended() {
        let late = clock() >= bound + 2 * COLLECTED;
        assert!(!late, "the keeper of the leg {row:?} runs on");
        std::thread::sleep(Duration::from_millis(5));
    }
    let said = streams.map(|mut stream| {
        let mut bytes = Vec::new();
        io::Seek::rewind(&mut stream).expect("a stream rewinds");
        stream.read_to_end(&mut bytes).expect("a stream reads");
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let leads = session(pin.pid) == Some(pin.pid);
    assert!(leads, "premise: the keeper leads a session: {said:?}");
    let mut left = members(pin.pid);
    left.retain(|&pid| pid != pin.pid);
    let ended = pin.report(libc::WEXITED);
    pin.released();
    (ended, said, left)
}

/// The keeper's part of a leg, as [`own_leg`] states it. The kill by a number is of a child that this
/// process has not collected, and nothing else here collects one.
///
/// # Panics
///
/// Behind the end of all that was below the keeper, where the leg did not exit with 0 or was ended at
/// `bound`, and where a process outlives its kill by [`COLLECTED`].
fn keeps(row: &str, bound: Duration) {
    use rustix::process::{Pid, Signal, getpid, kill_process, set_child_subreaper, setsid};
    setsid().expect("premise: the keeper leads a session");
    set_child_subreaper(Some(getpid())).expect("premise: the keeper is a subreaper");
    let leg = again(&format!("leg {row}"))
        .spawn()
        .map(|leg| leg.id())
        .expect("the leg starts");
    let ended = loop {
        match report(leg, libc::WEXITED) {
            Ok(None) if clock() < bound => std::thread::sleep(Duration::from_millis(2)),
            ended => break ended,
        }
    };
    let begun = clock();
    let own = getpid().as_raw_nonzero().get();
    loop {
        let late = clock() >= begun + COLLECTED;
        assert!(!late, "a process of the leg {row:?} outlives its kill");
        for pid in processes() {
            if matches!(Stat::read(pid), Ok(Some(stat)) if stat.parent == own) {
                let _ = kill_process(Pid::from_raw(pid).expect("a positive id"), Signal::KILL);
            }
        }
        match waitid(libc::P_ALL, 0, libc::WEXITED) {
            Ok(Some(_)) => {}
            Ok(None) => std::thread::sleep(Duration::from_millis(1)),
            Err(error) if error.raw_os_error() == Some(libc::ECHILD) => break,
            Err(error) => panic!("the keeper collects its children: {error}"),
        }
    }
    assert!(
        matches!(ended, Ok(Some((libc::CLD_EXITED, 0)))),
        "the leg {row:?} ended with {ended:?}; `Ok(None)` is a leg that ran to its bound"
    );
}

/// `answered` waits ten seconds for the answer of a worker that opens the FIFO `fifo` for
/// reading, and returns that wait's result with whether the worker has answered or ended. A
/// blocking read-only open of a FIFO waits for a writer, so where the wait times out,
/// `answered` opens the FIFO for writing without
/// blocking and closes it, again and again for up to twenty seconds, until the worker answers. That
/// open succeeds only once the FIFO has a reader, so it releases a worker inside a blocking open, and
/// the close ends a read that waits for the FIFO's last writer. An answer that such a release
/// brings is dropped: the first wait's result stands, so a caller fails by its timeout. A caller
/// joins the worker only where the flag holds; a worker that has neither answered nor ended at
/// the bound stays detached.
pub(crate) fn answered<T>(
    fifo: &Path,
    answers: &std::sync::mpsc::Receiver<T>,
) -> (Result<T, std::sync::mpsc::RecvTimeoutError>, bool) {
    let timeout = std::sync::mpsc::RecvTimeoutError::Timeout;
    let first = answers.recv_timeout(Duration::from_secs(10));
    let mut ended = first.as_ref().err() != Some(&timeout);
    let begun = Instant::now();
    while !ended && begun.elapsed() < Duration::from_secs(20) {
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(fifo);
        let pause = Duration::from_millis(if writer.is_ok() { 100 } else { 1 });
        drop(writer);
        ended = answers.recv_timeout(pause).err() != Some(timeout);
    }
    (first, ended)
}

/// The read of a FIFO through [`marker`] returns at once: the case fails by the ten seconds of
/// [`answered`] where that open waits for a writer, and joins the worker once the worker has
/// answered or ended.
#[test]
fn a_marker_is_read_from_a_regular_file_within_its_bound_and_refused_otherwise() {
    let mut scratch = Scratch::made("marker");
    let record = b"7 (a b) \xff) S 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 99 0 0\n";
    let file = scratch
        .file("file", &record.repeat(2))
        .expect("the marker is written");
    let fifo = scratch.fifo("fifo").expect("the FIFO is made");
    let link = scratch.link("link", &file).expect("the link is made");
    let bound = usize::try_from(MARKER_BOUND).expect("the bound fits");
    let long = scratch
        .file("long", &vec![b'x'; bound + 1])
        .expect("the long file is written");
    let stat = Stat {
        pid: 7,
        state: b'S',
        parent: 1,
        group: 7,
        start: 99,
    };
    let (refusal, refused) = std::sync::mpsc::channel();
    let probed = fifo.clone();
    let worker = std::thread::spawn(move || {
        refusal.send(marker(&probed).map_err(|error| error.to_string()))
    });
    let (blocked, ended) = answered(&fifo, &refused);
    if ended {
        let _ = worker.join();
    }
    let (read, linked, oversized) = (records(&file), marker(&link), marker(&long));
    scratch.removed().expect("the scratch directory is removed");
    assert_eq!(read.expect("a regular file reads"), [stat, stat]);
    let refusal = blocked.expect("the read of a FIFO returns at once");
    assert!(
        refusal.is_err_and(|error| error.ends_with("is no regular file")),
        "a FIFO is refused by its type"
    );
    assert_eq!(
        linked.map_err(|error| error.raw_os_error()),
        Err(Some(libc::ELOOP)),
        "a link at the marker's name is refused"
    );
    assert!(
        oversized.is_err_and(|error| error
            .to_string()
            .ends_with("holds more than a marker's bound")),
        "a marker past the bound is refused"
    );
}

#[test]
fn a_released_pin_sends_its_process_no_signal() {
    own_leg!();
    let mut child = Command::new("/bin/sh")
        .args(["-c", "read line; exit 0"])
        .stdin(Stdio::piped())
        .spawn()
        .expect("the shell starts");
    Pinned::child(&child).released();
    drop(child.stdin.take());
    let status = child.wait().expect("the shell is waited for");
    assert!(status.success(), "the released shell ended with {status}");
}

#[test]
fn a_pin_tells_its_process_s_stat_record_from_one_of_another_field_or_of_an_ended_process() {
    own_leg!();
    let mut child = Command::new("/bin/sh")
        .args(["-c", "read line; exit 0"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("the shell starts");
    let pin = Pinned::child(&child);
    let own = Stat::read(pin.pid)
        .expect("the shell's record reads")
        .expect("the shell stands");
    let others = [
        Stat {
            start: own.start.wrapping_sub(1),
            ..own
        },
        Stat {
            pid: own.pid.wrapping_add(1),
            ..own
        },
        Stat {
            parent: own.parent.wrapping_add(1),
            ..own
        },
        Stat {
            group: own.group.wrapping_add(1),
            ..own
        },
    ];
    let lived = pin.wrote(&own).ok();
    let told = others.map(|record| pin.wrote(&record).ok());
    child.kill().expect("the shell is killed");
    while !pin.ended() {
        std::thread::sleep(Duration::from_millis(1));
    }
    let ended = Stat::read(pin.pid).ok().flatten();
    let unreaped = pin.wrote(&own).ok();
    child.wait().expect("the shell is reaped");
    call_answered(libc::SYS_openat, libc::EPERM);
    let after = pin.wrote(&own).ok();
    pin.released();
    assert_eq!(lived, Some(true));
    assert_eq!(told, [Some(false); 4]);
    assert_eq!(
        ended.map(|ended| (ended.pid, ended.start, ended.parent, ended.group)),
        Some((own.pid, own.start, own.parent, own.group)),
        "the ended shell keeps its record until its reap"
    );
    assert_eq!(unreaped, Some(false), "an ended process wrote no record");
    assert_eq!(after, Some(false), "a reaped process wrote no record");
}

/// [`Scratch::made`] creates a directory by exclusive `mkdir` at mode 0700 and holds it open.
/// `Scratch` creates each entry exclusively relative to its held parent. It records a regular
/// file's device and inode from its descriptor, and for a FIFO and a symlink the identity found
/// at the name after creation. [`Scratch::removed`] attempts to unlink a name beneath its held
/// parent after a lookup of the named entry itself returns the recorded identity. The name can
/// change between lookup and unlink. It holds no descriptor of a file, a FIFO or a link behind
/// the entry's making, so a recorded identity is a pair of numbers read once: an entry made at
/// the name behind the original's removal can take that pair, and is then unlinked in the
/// original's place. This `Scratch` stays apart from the tools crate's checked
/// helper: it removes each entry beneath a directory it holds open and by the entry's recorded
/// identity, where the helper removes its tree by name.
struct Scratch {
    path: std::path::PathBuf,
    top: fs::File,
    below: Vec<(std::ffi::CString, fs::File)>,
    made: Vec<(Option<usize>, std::ffi::CString, Identity)>,
}

fn unlinked(held: libc::c_int, name: &CStr, made: Identity, flags: libc::c_int) -> io::Result<()> {
    let differs = || {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name:?} is missing or names another entry than the one made"),
        )
    };
    match looked_up(held, name) {
        Ok(found) if found == made => {}
        Ok(_) => return Err(differs()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Err(differs()),
        Err(error) => return Err(error),
    }
    // SAFETY: `unlinkat` reads the NUL-terminated `name`, which outlives the call.
    if unsafe { libc::unlinkat(held, name.as_ptr(), flags) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn beneath(held: libc::c_int, name: &CStr) -> io::Result<Vec<u8>> {
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `openat` reads the NUL-terminated `name` and takes its flags by value.
    let number = unsafe { libc::openat(held, name.as_ptr(), flags) };
    if number < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `from_raw_fd` requires exclusive ownership of `number`, which `openat` returned.
    let mut file = unsafe { fs::File::from_raw_fd(number) };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

fn created(held: libc::c_int, name: &CStr, bytes: &[u8]) -> io::Result<fs::File> {
    use std::io::Write;
    let flags = libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    let mode: libc::c_uint = 0o600;
    // SAFETY: `openat` reads the NUL-terminated `name` and takes its flags and mode by value.
    let number = unsafe { libc::openat(held, name.as_ptr(), flags, mode) };
    if number < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `from_raw_fd` requires exclusive ownership of `number`, which `openat` returned.
    let mut file = unsafe { fs::File::from_raw_fd(number) };
    file.write_all(bytes)?;
    Ok(file)
}

fn held_directory(from: libc::c_int, name: &CStr) -> io::Result<fs::File> {
    use std::os::unix::fs::MetadataExt;
    let flags = libc::O_RDONLY | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `openat` reads the NUL-terminated `name` and takes its flags by value.
    let number = unsafe { libc::openat(from, name.as_ptr(), flags) };
    if number < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `from_raw_fd` requires exclusive ownership of `number`, which `openat` returned.
    let directory = unsafe { fs::File::from_raw_fd(number) };
    let status = directory.metadata()?;
    let empty = fs::read_dir(format!("/proc/self/fd/{number}"))?
        .next()
        .is_none();
    // SAFETY: `geteuid` takes no argument.
    let own = status.uid() == unsafe { libc::geteuid() };
    if !own || status.mode() & 0o077 != 0 || !empty {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{name:?} is no empty directory of the caller's at mode 0700"),
        ));
    }
    Ok(directory)
}

impl Scratch {
    fn made(tag: &str) -> Self {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        loop {
            let at = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let name = format!("kestrike-tools-{tag}-{}-{at}", std::process::id());
            let path = std::env::temp_dir().join(name);
            let named = std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
            // SAFETY: `mkdir` reads the NUL-terminated `named`, which outlives the call.
            if unsafe { libc::mkdir(named.as_ptr(), 0o700) } != 0 {
                let error = io::Error::last_os_error();
                assert_eq!(
                    error.kind(),
                    io::ErrorKind::AlreadyExists,
                    "{named:?}: {error}"
                );
                continue;
            }
            let top = held_directory(libc::AT_FDCWD, &named)
                .unwrap_or_else(|error| panic!("{}: {error}", path.display()));
            let (below, made) = (Vec::new(), Vec::new());
            break Self {
                path,
                top,
                below,
                made,
            };
        }
    }

    fn within(&self, name: &str) -> io::Result<(Option<usize>, std::ffi::CString)> {
        let Some((directory, last)) = name.split_once('/') else {
            return Ok((None, std::ffi::CString::new(name)?));
        };
        let held =
            |(held, _): &(std::ffi::CString, fs::File)| held.to_bytes() == directory.as_bytes();
        let index = self.below.iter().position(held);
        let index = index.ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        Ok((Some(index), std::ffi::CString::new(last)?))
    }

    fn held(&self, within: Option<usize>) -> libc::c_int {
        within
            .map_or(&self.top, |index| &self.below[index].1)
            .as_raw_fd()
    }

    fn directory(&mut self, name: &str) -> io::Result<std::path::PathBuf> {
        let named = std::ffi::CString::new(name)?;
        // SAFETY: `mkdirat` reads the NUL-terminated `named`, which outlives the call.
        if unsafe { libc::mkdirat(self.top.as_raw_fd(), named.as_ptr(), 0o700) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let held = held_directory(self.top.as_raw_fd(), &named)?;
        self.below.push((named, held));
        Ok(self.path.join(name))
    }

    fn file(&mut self, name: &str, bytes: &[u8]) -> io::Result<std::path::PathBuf> {
        let (within, named) = self.within(name)?;
        let file = created(self.held(within), &named, bytes)?;
        let made = identity(file.as_raw_fd())?;
        self.made.push((within, named, made));
        Ok(self.path.join(name))
    }

    fn fifo(&mut self, name: &str) -> io::Result<std::path::PathBuf> {
        let (within, named) = self.within(name)?;
        // SAFETY: `mkfifoat` reads the NUL-terminated `named`, which outlives the call.
        if unsafe { libc::mkfifoat(self.held(within), named.as_ptr(), 0o600) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let made = looked_up(self.held(within), &named)?;
        self.made.push((within, named, made));
        Ok(self.path.join(name))
    }

    fn link(&mut self, name: &str, target: &Path) -> io::Result<std::path::PathBuf> {
        let (within, named) = self.within(name)?;
        let target = std::ffi::CString::new(target.as_os_str().as_bytes())?;
        // SAFETY: `symlinkat` reads the two NUL-terminated strings, which outlive the call.
        if unsafe { libc::symlinkat(target.as_ptr(), self.held(within), named.as_ptr()) } != 0 {
            return Err(io::Error::last_os_error());
        }
        let made = looked_up(self.held(within), &named)?;
        self.made.push((within, named, made));
        Ok(self.path.join(name))
    }

    fn removed(mut self) -> io::Result<()> {
        let mut first = None;
        for (within, name, made) in std::mem::take(&mut self.made).into_iter().rev() {
            if let Err(error) = unlinked(self.held(within), &name, made, 0) {
                first.get_or_insert(error);
            }
        }
        if let Some(error) = first {
            return Err(error);
        }
        let top = self.top.as_raw_fd();
        for (name, held) in std::mem::take(&mut self.below) {
            let made = identity(held.as_raw_fd())?;
            unlinked(top, &name, made, libc::AT_REMOVEDIR)?;
        }
        let named = std::ffi::CString::new(self.path.as_os_str().as_bytes())?;
        unlinked(libc::AT_FDCWD, &named, identity(top)?, libc::AT_REMOVEDIR)
    }
}

#[test]
fn a_scratch_guard_removes_its_entries_and_leaves_a_substituted_tree_and_a_link_s_target() {
    let mut plain = Scratch::made("guard");
    let at = plain.path.clone();
    plain.directory("below").expect("a directory is made");
    plain.file("below/inner", b"inner").expect("a file is made");
    plain.file("outer", b"outer").expect("a file is made");
    let ordinary = plain.removed().map_err(|error| error.to_string());
    let left = fs::symlink_metadata(&at)
        .map(drop)
        .map_err(|error| error.kind());

    let mut linked = Scratch::made("guard");
    let target = linked.file("target", b"kept").expect("a file is made");
    linked.link("file", &target).expect("a link is planted");
    let planted = linked.file("file", b"new").map_err(|error| error.kind());
    let kept = fs::read(&target).ok();
    let cleared = linked.removed().map_err(|error| error.to_string());

    let mut moved = Scratch::made("guard");
    moved.file("own", b"own").expect("a file is made");
    let path = |path: &Path| std::ffi::CString::new(path.as_os_str().as_bytes()).expect("a path");
    let (name, aside) = (path(&moved.path), path(&moved.path.with_extension("aside")));
    let original = moved.top.try_clone().expect("the top is held twice");
    let original = identity(original.as_raw_fd()).map(|made| (original, made));
    let (_original, first) = original.expect("the top has an identity");
    // SAFETY: `mkdir` and `rename` read the NUL-terminated `name` and `aside`, which outlive the
    // calls.
    let staged = unsafe {
        libc::mkdir(aside.as_ptr(), 0o700) == 0
            && libc::rename(name.as_ptr(), aside.as_ptr()) == 0
            && libc::mkdir(name.as_ptr(), 0o700) == 0
    };
    assert!(staged, "premise: {}", io::Error::last_os_error());
    let substitute = held_directory(libc::AT_FDCWD, &name).expect("the substitute is held");
    let within = substitute.as_raw_fd();
    let other = created(within, c"other", b"other").expect("a file is planted");
    let other = identity(other.as_raw_fd()).expect("the file has an identity");
    let refused = moved.removed().map_err(|error| error.kind());
    let stands = beneath(within, c"other").ok();
    let second = identity(within).expect("the substitute has an identity");
    let withdrawn = unlinked(within, c"other", other, 0)
        .and_then(|()| unlinked(libc::AT_FDCWD, &name, second, libc::AT_REMOVEDIR))
        .map_err(|error| error.to_string());
    let emptied = unlinked(libc::AT_FDCWD, &aside, first, libc::AT_REMOVEDIR)
        .map_err(|error| error.to_string());

    assert_eq!(ordinary, Ok(()), "the guard removes what it made");
    assert_eq!(left, Err(io::ErrorKind::NotFound), "the name is gone");
    assert_eq!(
        planted,
        Err(io::ErrorKind::AlreadyExists),
        "a link's name is taken"
    );
    assert_eq!(
        kept.as_deref(),
        Some(&b"kept"[..]),
        "the link's target stands"
    );
    assert_eq!(cleared, Ok(()), "the guard removes the link and the target");
    assert_eq!(
        refused,
        Err(io::ErrorKind::InvalidData),
        "a substituted name is told"
    );
    assert_eq!(
        stands.as_deref(),
        Some(&b"other"[..]),
        "the substituted tree stands"
    );
    assert_eq!(withdrawn, Ok(()), "the case removes the substitute");
    assert_eq!(
        emptied,
        Ok(()),
        "the held directory holds no entry of the guard"
    );
}

#[test]
fn a_scratch_guard_leaves_an_entry_that_took_a_recorded_leaf_s_name() {
    for nested in [false, true] {
        let mut scratch = Scratch::made("leaf");
        let at = std::ffi::CString::new(scratch.path.as_os_str().as_bytes()).expect("a path");
        let leaf = if nested {
            scratch.directory("below").expect("a directory is made");
            "below/leaf"
        } else {
            "leaf"
        };
        scratch.file(leaf, b"made").expect("a file is made");
        scratch.file("kept", b"kept").expect("a file is made");
        let top = scratch.top.try_clone().expect("the top is held twice");
        let parent = scratch.below.first().map_or(&scratch.top, |(_, held)| held);
        let parent = parent.try_clone().expect("the parent is held twice");
        let (held, own) = (parent.as_raw_fd(), top.as_raw_fd());
        let made = looked_up(held, c"leaf").expect("the leaf is found");
        // SAFETY: `renameat` reads the two NUL-terminated literals.
        let aside = unsafe { libc::renameat(held, c"leaf".as_ptr(), held, c"aside".as_ptr()) };
        assert_eq!(aside, 0, "the recorded leaf is moved aside");
        let other = created(held, c"leaf", b"other").expect("another file takes the name");
        let other = identity(other.as_raw_fd()).expect("the file has an identity");

        let refused = scratch.removed().map_err(|error| error.kind());
        let stands = beneath(held, c"leaf").ok();
        let same = looked_up(held, c"leaf").ok() == Some(other);
        let kept = looked_up(own, c"kept").map(drop);
        let kept = kept.map_err(|error| error.kind());
        let mut cleared = vec![
            unlinked(held, c"leaf", other, 0),
            unlinked(held, c"aside", made, 0),
        ];
        if nested {
            let below = identity(held).expect("the directory has an identity");
            cleared.push(unlinked(own, c"below", below, libc::AT_REMOVEDIR));
        }
        let whole = identity(own).expect("the top has an identity");
        cleared.push(unlinked(libc::AT_FDCWD, &at, whole, libc::AT_REMOVEDIR));
        let cleared: Vec<_> = cleared
            .into_iter()
            .filter_map(|outcome| outcome.err().map(|error| error.to_string()))
            .collect();

        assert_eq!(
            refused,
            Err(io::ErrorKind::InvalidData),
            "nested {nested}: a replaced leaf is told"
        );
        assert_eq!(
            stands,
            Some(b"other".to_vec()),
            "nested {nested}: the replacement's bytes stand"
        );
        assert!(same, "nested {nested}: the name holds the replacement");
        assert_eq!(
            kept,
            Err(io::ErrorKind::NotFound),
            "nested {nested}: the guard removes its other entry"
        );
        assert_eq!(
            cleared,
            Vec::<String>::new(),
            "nested {nested}: the case removes what remains"
        );
    }
}

/// The environment variable that marks the run of the case below inside its own mount namespace.
const MOUNTED: &str = "KESTRIKE_PROCESS_SUPPORT_MOUNTED";

/// Bind-mounts `source` over `target`.
fn bound(source: &Path, target: &str) {
    let from = std::ffi::CString::new(source.as_os_str().as_bytes()).expect("a path");
    let onto = std::ffi::CString::new(target).expect("a path");
    // SAFETY: `mount` reads the two NUL-terminated paths, which outlive the call, and takes a
    // null type and null data for a bind mount.
    let mounted = unsafe {
        libc::mount(
            from.as_ptr(),
            onto.as_ptr(),
            std::ptr::null(),
            libc::MS_BIND,
            std::ptr::null(),
        )
    };
    assert_eq!(
        mounted,
        0,
        "premise: {} is mounted over {target}: {}",
        source.display(),
        io::Error::last_os_error()
    );
}

/// [`opened`] owns a pidfd of a child and of a live process that is no child, and refuses an id
/// below 1, as [`Pinned::handed`] refuses 0. The test bind-mounts a directory containing the copied
/// `fdinfo` record over
/// `/proc/thread-self/fdinfo`, and a copy of the caller's status over that status, in a mount
/// namespace of its own: a read by path takes each copy, and the reads beneath the held `/proc`
/// refuse each with `EXDEV`. The test bind-mounts a copy of a carrier's environment, which holds
/// the token, over the `environ` record of a child that holds none: [`Pinned::carrying`] pins the
/// carrier and refuses the child with `EXDEV` while the child's pidfd still opens. The case skips
/// the namespace legs on a host where `unshare` cannot make a user and a mount namespace.
#[test]
fn a_pidfd_is_owned_only_through_records_beneath_the_held_proc() {
    const CARRIED: &str = "KESTRIKE_PROCESS_SUPPORT_CARRIED";
    own_leg!();
    let module = module_path!()
        .split_once("::")
        .map_or("", |(_, module)| module);
    let id = format!("{module}::a_pidfd_is_owned_only_through_records_beneath_the_held_proc");
    let child = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|child| child.id())
        .expect("premise: `sleep` starts");
    let pid = libc::pid_t::try_from(child).expect("a process id fits pid_t");
    if std::env::var(MOUNTED).ok().as_deref() != Some(id.as_str()) {
        for none in [0, -1] {
            let refused = opened(none).expect_err("an id of no one process gives a pidfd");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        }
        let own = opened(pid).expect("a child's pidfd is owned");
        let refused = Pinned::handed(0, own).map(Pinned::released);
        let refused = refused.expect_err("an id of no one process gives a pin");
        assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        let held = opened(pid);
        // SAFETY: `getppid` takes no argument.
        let parent = opened(unsafe { libc::getppid() });
        drop(held.expect("a child's pidfd is owned"));
        drop(parent.expect("the pidfd of a live process that is no child is owned"));
        let unshared = ["--user", "--map-root-user", "--mount"];
        let probe = Command::new("unshare")
            .args(unshared)
            .arg("true")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .output();
        if !probe.as_ref().is_ok_and(|probe| probe.status.success()) {
            let refusal = match &probe {
                Ok(probe) => String::from_utf8_lossy(&probe.stderr).trim().to_owned(),
                Err(error) => error.to_string(),
            };
            eprintln!(
                "not run: `unshare {}` makes no namespace on this host: {refusal}",
                unshared.join(" ")
            );
            return;
        }
        let output = Command::new("unshare")
            .args(unshared)
            .arg(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", &id, "--nocapture", "--test-threads=1"])
            .env(MOUNTED, &id)
            .stdin(Stdio::null())
            .output()
            .expect("premise: `unshare` starts");
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
            "{output:?}"
        );
        return;
    }
    let mut scratch = Scratch::made("mounted");
    let root = proc_root().expect("premise: `/proc` is the process file system");
    let device = own_namespace(&root).expect("premise: `/proc` numbers the case");
    let held = opened(pid).expect("premise: a child's pidfd is owned");
    let shown = shows(&root, held.as_raw_fd(), pid, device);
    let carrier = Command::new("sleep")
        .arg("60")
        .env(CARRIED, &id)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(|child| child.id())
        .expect("premise: `sleep` starts");
    let carrying = libc::pid_t::try_from(carrier).expect("a process id fits pid_t");
    let token = [CARRIED.as_bytes(), b"=", id.as_bytes()].concat();
    let carries = |environ: &[u8]| environ.split(|&byte| byte == 0).any(|entry| entry == token);
    let environ = format!("/proc/{pid}/environ");
    let own = fs::read(&environ).expect("premise: the child's environment reads by its path");
    let pinned = Pinned::carrying(carrying, CARRIED, OsStr::new(&id)).map(Pinned::released);
    let genuine = fs::read(format!("/proc/{carrying}/environ"))
        .expect("premise: the carrier's environment reads by its path");
    let copy = scratch
        .file("environ", &genuine)
        .expect("the copy is written");
    bound(&copy, &environ);
    let taken = fs::read(&environ).ok();
    let armed = Pinned::carrying(pid, CARRIED, OsStr::new(&id)).map(Pinned::released);
    let reopened = opened(pid).map(drop);
    let number = held.as_raw_fd().to_string();
    let info = format!("/proc/thread-self/fdinfo/{number}");
    let status = "/proc/thread-self/status";
    let mut crossed = Vec::new();
    for (record, name) in [(info.as_str(), "fdinfo"), (status, "status")] {
        let text = fs::read(record).expect("premise: the record reads by its path");
        let beneath = if name == "fdinfo" {
            let copy = scratch
                .directory(name)
                .expect("the copy's directory is made");
            let inner = format!("{name}/{number}");
            scratch.file(&inner, &text).expect("the copy is written");
            bound(&copy, "/proc/thread-self/fdinfo");
            shows(&root, held.as_raw_fd(), pid, device).map(drop)
        } else {
            let copy = scratch.file(name, &text).expect("the copy is written");
            bound(&copy, record);
            opened(pid).map(drop)
        };
        let by_path = marker(Path::new(record)).ok();
        crossed.push((name, by_path == Some(text), beneath));
    }
    let _ = scratch.removed();
    assert_eq!(shown.ok(), Some(true), "a genuine fdinfo names no pidfd");
    assert!(
        !carries(&own),
        "premise: the child's environment holds no token"
    );
    pinned.expect("the carrier is pinned by its own environment");
    assert!(
        carries(&genuine),
        "premise: the carrier's environment holds the token"
    );
    assert!(
        taken.is_some_and(|taken| taken == genuine),
        "premise: a read by path takes the copy of environ"
    );
    reopened.expect("premise: the child's pidfd opens beside the mounted copy");
    let refused = armed.expect_err("a copy of another process's environment arms a pin");
    assert_eq!(
        refused.raw_os_error(),
        Some(libc::EXDEV),
        "environ: {refused}"
    );
    for (name, mounted, beneath) in crossed {
        assert!(mounted, "premise: a read by path takes the copy of {name}");
        let refused = beneath.expect_err("a record on another mount is read");
        assert_eq!(
            refused.raw_os_error(),
            Some(libc::EXDEV),
            "{name}: {refused}"
        );
    }
}

fn value(val: i64) -> libc::seccomp_notif_resp {
    libc::seccomp_notif_resp {
        id: 0,
        val,
        error: 0,
        flags: 0,
    }
}

pub(crate) fn failure(errno: libc::c_int) -> libc::seccomp_notif_resp {
    libc::seccomp_notif_resp {
        error: -errno,
        ..value(0)
    }
}

/// The kernel runs the reported call as the thread made it.
pub(crate) fn continued() -> libc::seccomp_notif_resp {
    let flags = u32::try_from(libc::SECCOMP_USER_NOTIF_FLAG_CONTINUE).expect("the flag fits");
    libc::seccomp_notif_resp { flags, ..value(0) }
}

fn statement(code: u32, jt: u8, jf: u8, k: u32) -> libc::sock_filter {
    libc::sock_filter {
        code: u16::try_from(code).expect("a BPF code fits 16 bits"),
        jt,
        jf,
        k,
    }
}

fn filtered(calls: &[libc::c_long], action: u32, flags: libc::c_long) -> libc::c_long {
    let mut filter = vec![statement(
        libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
        0,
        0,
        0,
    )];
    for (left, call) in (1..=calls.len()).rev().zip(calls) {
        let call = u32::try_from(*call).expect("a system call number");
        let left = u8::try_from(left).expect("a jump fits");
        filter.push(statement(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            left,
            0,
            call,
        ));
    }
    filter.push(statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW));
    filter.push(statement(libc::BPF_RET, 0, 0, action));
    installed(&mut filter, flags)
}

/// Installs `filter` on the calling thread and returns what `seccomp` returns.
fn installed(filter: &mut [libc::sock_filter], flags: libc::c_long) -> libc::c_long {
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("the filter's length fits"),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    assert_eq!(unprivileged, 0, "{}", io::Error::last_os_error());
    let mode = u64::from(libc::SECCOMP_SET_MODE_FILTER);
    let mode = libc::c_long::try_from(mode).expect("the mode fits");
    let read = (&raw const program) as usize as libc::c_long;
    // SAFETY: `seccomp` reads `program` and the statements of `filter`, which both live through
    // the call.
    unsafe { raw(libc::SYS_seccomp, [mode, flags, read, 0, 0, 0]) }
}

/// `call_answered` installs on the calling thread a filter that answers each call of number
/// `call` with `errno`.
///
/// # Panics
///
/// `call_answered` panics if `errno` is negative or `filtered` returns a nonzero value.
pub(crate) fn call_answered(call: libc::c_long, errno: libc::c_int) {
    let action = libc::SECCOMP_RET_ERRNO | u32::try_from(errno).expect("an errno");
    let installed = filtered(&[call], action, 0);
    assert_eq!(installed, 0, "premise: {}", io::Error::last_os_error());
}

/// `STATUS_AT` identifies the syscall that reads file metadata by path relative to a directory
/// descriptor.
#[cfg(any(target_arch = "arm", target_arch = "x86"))]
const STATUS_AT: libc::c_long = libc::SYS_fstatat64;
#[cfg(not(any(target_arch = "arm", target_arch = "x86")))]
const STATUS_AT: libc::c_long = libc::SYS_newfstatat;

fn status_answered(errno: libc::c_int) {
    for call in [STATUS_AT, libc::SYS_fstat] {
        call_answered(call, errno);
    }
}

/// Installs on the calling thread a filter that answers the status call of a descriptor number
/// with `EPERM`: each `fstat`, and each `newfstatat` of an empty path, except through the
/// descriptor `kept`. It allows every other system call, the status of a name among them.
fn number_status_refused(kept: libc::c_int) {
    let number = |call: libc::c_long| u32::try_from(call).expect("a system call number");
    // `seccomp_data` holds each argument as 8 bytes from offset 16. A big-endian target stores
    // an argument's low word 4 bytes further.
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let load = |index: u32| {
        let at = 16 + 8 * index + low;
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, at)
    };
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let empty = u32::try_from(libc::AT_EMPTY_PATH).expect("the flag fits");
    let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).expect("an errno");
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        statement(equal, 3, 0, number(libc::SYS_fstat)),
        statement(equal, 0, 5, number(STATUS_AT)),
        load(3),
        statement(equal, 0, 3, empty),
        load(0),
        statement(equal, 1, 0, kept.cast_unsigned()),
        statement(libc::BPF_RET, 0, 0, refusal),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    let installed = installed(&mut filter, 0);
    assert_eq!(installed, 0, "premise: {}", io::Error::last_os_error());
}

/// `answering` is [`hearing`] with a response that rests on the call's index alone.
pub(crate) fn answering(
    call: libc::c_long,
    mut answer: impl FnMut(usize) -> libc::seccomp_notif_resp + Send + 'static,
) -> std::sync::mpsc::Receiver<()> {
    hearing(&[call], move |index, _| answer(index))
}

/// `hearing` installs on the calling thread a filter that reports each call of the numbers `calls`
/// to a listener. A thread started ahead of the installation sends, for each reported call,
/// the response `answer` gives, and then one unit to the returned receiver. `answer` takes the
/// call's index and the kernel's notice of it, which holds the call's number and arguments, each as
/// the whole register, and the id of the thread that made it. The listener answers as long as a
/// filtered thread lives. The index counts the calls given to `answer`: a call that its thread left
/// ahead of the answer, killed or interrupted, keeps the index it was given and takes no answer and
/// no unit.
pub(crate) fn hearing(
    calls: &[libc::c_long],
    mut answer: impl FnMut(usize, &libc::seccomp_notif) -> libc::seccomp_notif_resp + Send + 'static,
) -> std::sync::mpsc::Receiver<()> {
    let (hand, taken) = std::sync::mpsc::channel::<OwnedFd>();
    let (told, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(listener) = taken.recv() else {
            return;
        };
        let mut index = 0;
        loop {
            let mut reported = libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `reported` is one initialized `pollfd` that outlives the call.
            let polled = unsafe { libc::poll(&raw mut reported, 1, -1) };
            // The end of the last filtered thread shows as a hang-up with no call to read.
            if polled != 1 || reported.revents & libc::POLLIN == 0 {
                return;
            }
            // SAFETY: `seccomp_notif` holds integers alone, so all-zero bytes are a value of it.
            let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
            let (receive, send) = (
                libc::SECCOMP_IOCTL_NOTIF_RECV,
                libc::SECCOMP_IOCTL_NOTIF_SEND,
            );
            // The kernel refuses a receive or a send with `ENOENT` where the call's thread has left
            // the call.
            let gone = || io::Error::last_os_error().raw_os_error() == Some(libc::ENOENT);
            // SAFETY: the `ioctl` writes `notice`, storage for one `seccomp_notif`.
            match unsafe { libc::ioctl(listener.as_raw_fd(), receive, &raw mut notice) } {
                0 => {}
                _ if gone() => continue,
                _ => return,
            }
            let mut response = answer(index, &notice);
            index += 1;
            response.id = notice.id;
            // SAFETY: the `ioctl` reads `response`, which lives through the call.
            match unsafe { libc::ioctl(listener.as_raw_fd(), send, &raw mut response) } {
                0 => {}
                _ if gone() => continue,
                _ => return,
            }
            let _ = told.send(());
        }
    });
    let flags = libc::c_long::try_from(libc::SECCOMP_FILTER_FLAG_NEW_LISTENER).expect("a flag");
    let listener = filtered(calls, libc::SECCOMP_RET_USER_NOTIF, flags);
    let listener = libc::c_int::try_from(listener)
        .ok()
        .filter(|number| *number > 2);
    let listener = listener.unwrap_or_else(|| {
        panic!(
            "premise: the installation returns a listener: {}",
            io::Error::last_os_error()
        )
    });
    // SAFETY: Taking ownership requires the kernel's genuine success result for
    // `SECCOMP_FILTER_FLAG_NEW_LISTENER`: a newly allocated listener descriptor.
    let listener = unsafe { OwnedFd::from_raw_fd(listener) };
    hand.send(listener).expect("the listener's thread stands");
    answers
}

fn piped() -> (fs::File, fs::File) {
    let mut ends = [0; 2];
    // SAFETY: `pipe2` writes the two descriptors of a new pipe into `ends`.
    let made = unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC) };
    assert_eq!(made, 0, "premise: a pipe: {}", io::Error::last_os_error());
    // SAFETY: `pipe2` returned 0, so `ends` holds two new descriptors.
    unsafe {
        (
            fs::File::from_raw_fd(ends[0]),
            fs::File::from_raw_fd(ends[1]),
        )
    }
}

/// The count includes descriptors from 0 through 1023 for which `fcntl(F_GETFD)` succeeds.
fn open_descriptors() -> usize {
    // SAFETY: `F_GETFD` reads a descriptor's flags and takes its number by value.
    let open = |number: &libc::c_int| unsafe { libc::fcntl(*number, libc::F_GETFD, 0) } != -1;
    (0..1024).filter(open).count()
}

/// Whether no descriptor stands at `number`.
fn closed(number: libc::c_int) -> bool {
    // SAFETY: `F_GETFD` reads a descriptor's flags and takes its number by value.
    let flags = unsafe { libc::fcntl(number, libc::F_GETFD, 0) };
    flags == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::EBADF)
}

/// What the inner leg of the case below leaves behind, by its row. Each process holds the writing end of
/// the outer leg's pipe as its standard error, has written its line there and sleeps for a minute.
/// `pipe` is that end's path in `/proc`: the library's test executable hands no descriptor that it
/// inherited to a program that it starts. A second pipe tells this function that the lines are written.
fn leaves(row: &str, pipe: &str) {
    let held = fs::File::options().write(true).open(pipe);
    let held = held.expect("premise: the outer leg's pipe opens");
    let held = || held.try_clone().expect("premise: one more writer");
    let (written, tell) = io::pipe().expect("premise: a pipe");
    let sleeper = |ahead: &str| {
        let mut sleeper = Command::new("/bin/sh");
        let text = format!("{ahead}echo started >&2; echo started; exec sleep 60");
        let tell = tell.try_clone().expect("premise: a second writer");
        sleeper
            .args(["-c", &text])
            .stdin(Stdio::null())
            .stdout(tell)
            .stderr(held());
        sleeper
    };
    let starts = |mut sleeper: Command| drop(sleeper.spawn().expect("premise: a shell starts"));
    let behind = "sleep 60 & echo started >&2; ";
    let lines = match row {
        "sleepers in groups of their own" => {
            for _ in 0..3 {
                let mut sleeper = sleeper("");
                sleeper.process_group(0);
                starts(sleeper);
            }
            3
        }
        "an orphan that holds the leg's streams" => {
            let mut parent = Command::new("/bin/sh");
            let ended = parent.args(["-c", behind]).stderr(held()).status();
            let ended = ended.is_ok_and(|ended| ended.success());
            assert!(ended, "premise: its parent ends");
            0
        }
        "a child that reaches no program" => {
            let mut stands = Command::new("true");
            stands.stderr(held());
            let ends = [libc::STDERR_FILENO, tell.as_raw_fd()];
            // SAFETY: between fork and exec the child calls `write` and `pause`, which are
            // async-signal-safe, over descriptors that it has from the fork. `write` reads the eight
            // bytes of a literal.
            unsafe {
                stands.pre_exec(move || {
                    for end in ends {
                        libc::write(end, c"started\n".as_ptr().cast(), 8);
                    }
                    libc::pause();
                    Ok(())
                });
            }
            std::thread::spawn(move || started(stands));
            1
        }
        "a start whose handle does not come" => {
            drop(answering(libc::SYS_recvmsg, |_| failure(libc::EMFILE)));
            let refused = started(sleeper("")).map(|(_, pin)| pin.pid);
            let refused = refused.map_err(|error| error.raw_os_error());
            assert_eq!(refused, Err(Some(libc::EMFILE)), "premise: it fails");
            1
        }
        "two processes of another session" => {
            let mut leader = sleeper(behind);
            // SAFETY: between fork and exec the child makes the one `setsid` call, which is
            // async-signal-safe and touches no memory.
            unsafe { leader.pre_exec(|| Ok(rustix::process::setsid().map(drop)?)) };
            starts(leader);
            1
        }
        _ => {
            starts(sleeper(""));
            1
        }
    };
    let mut told = vec![0; lines * "started\n".len()];
    let read = (&written).read_exact(&mut told);
    read.expect("premise: each line comes");
    if row == "a leg that aborts" {
        let behavior = rustix::process::DumpableBehavior::NotDumpable;
        rustix::process::set_dumpable_behavior(behavior).expect("premise: no core");
        std::process::abort();
    } else if row.contains("poll") || row.contains("bound") {
        std::thread::sleep(Duration::from_secs(60));
    }
}

/// A leg's end ends and collects all that its case started, however the case ends. Each row runs an
/// inner leg that leaves processes, each of which would sleep for a minute. Two witnesses look behind
/// the inner leg's end, well inside that minute. [`kept`] finds no process of the keeper's session. And
/// the pipe whose writing end each process inherits reads to its end, which no read of it does while
/// one of them lives, whatever session it is in. The lines ahead of that end count the processes.
///
/// The leg of the last row sleeps on. It ends no sooner than its bound, and where the host is slow, it
/// has come to no line by then. So does the leg whose keeper's first poll is refused, and its keeper ends
/// it at once. Neither leg passes, nor does one that aborts, one whose line of a pass stands on standard
/// error, or one that left a process.
#[test]
fn a_leg_s_end_leaves_no_process_that_its_case_started() {
    let row = own_leg!(
        "sleepers in groups of their own",
        "an orphan that holds the leg's streams",
        "a child that reaches no program",
        "a start whose handle does not come",
        "two processes of another session",
        "a leg that aborts",
        "a leg whose keeper's poll is refused",
        "a leg that runs to its bound",
    );
    if let Some(("inner", inner)) = row.split_once(' ') {
        let (pipe, row) = inner.split_once(' ').expect("the inner row has two parts");
        eprintln!("said on standard error");
        return leaves(row, pipe);
    }
    let (count, within, passes) = match row.as_str() {
        "sleepers in groups of their own" => (3, 60, true),
        "two processes of another session" => (2, 60, true),
        "a leg that aborts" => (1, 60, false),
        "a leg whose keeper's poll is refused" => (0, 60, false),
        "a leg that runs to its bound" => (0, 2, false),
        _ => (1, 60, true),
    };
    let sleeper = Command::new("sleep").arg("60").spawn();
    let sleeper = sleeper.expect("premise: `sleep` starts").id();
    let sleeper = libc::pid_t::try_from(sleeper).expect("a process id fits pid_t");
    let own = session(0).expect("the case has a session");
    let seen = members(own).contains(&sleeper);
    assert!(seen, "a look at a session finds a process of it");

    let (mut pipe, sink) = io::pipe().expect("premise: a pipe");
    rustix::fs::fcntl_setfl(&pipe, rustix::fs::OFlags::NONBLOCK).expect("premise: its flag");
    let held = format!("/proc/{}/fd/{}", std::process::id(), sink.as_raw_fd());
    if row.contains("poll") {
        let (mut met, polls) = (false, libc::WEXITED | libc::WNOHANG);
        let poll = [libc::P_PID.into(), polls.cast_unsigned().into()];
        drop(hearing(&[libc::SYS_waitid], move |_, notice| {
            let first = !met && [notice.data.args[0], notice.data.args[3]] == poll;
            met |= first;
            if first {
                failure(libc::EPERM)
            } else {
                continued()
            }
        }));
    }
    let (begun, within) = (Instant::now(), Duration::from_secs(within));
    let (ended, [out, err], left) = kept(&format!("inner {held} {row}"), within);
    let took = begun.elapsed();
    drop(sink);
    let mut lines = String::new();
    let end = pipe.read_to_string(&mut lines);
    assert!(end.is_ok(), "{row}: a process lives on: {end:?}, {lines:?}");
    assert_eq!(left, [], "{row}: the processes of the keeper's session");
    let asleep = took < Duration::from_secs(50);
    assert!(asleep, "premise: {row}: they would sleep on: {took:?}");
    if count > 0 {
        let all = lines == "started\n".repeat(count);
        assert!(all, "premise: {row}: {lines:?}\n{out}\n{err}");
        assert!(err.contains("said on standard error"), "{row}: {err}");
    }
    let early = row.contains("bound") && took < within;
    assert!(!early, "{row}: it ends {took:?} behind its start");
    let verdict = |out: &str, left: &[libc::pid_t]| passed(&ended, out, left);
    assert_eq!(
        [
            verdict(&out, &left),
            verdict(&err, &left),
            verdict(&out, &[own])
        ],
        [passes, false, false],
        "{row}: the leg, one whose line stands on the other stream, and one that left a process: {ended:?}\n{out}\n{err}"
    );
}

/// [`kept`] holds its keeper by the handle alone: another case of the test executable can collect the
/// keeper, and then its number may name another process. A filter reads each call of the case's thread
/// that can kill, wait for or open a process by its number, with the call's first word. The only ones
/// met are waits, each for a process of the kind `P_PIDFD`. Behind them the case makes one call by a
/// number of each sort, and the listener has to read all four.
#[test]
fn a_keeper_is_polled_and_collected_through_its_handle_alone() {
    if own_leg!("outer") == "inner" {
        return;
    }
    let own = libc::c_long::from(std::process::id());
    let (kind, none) = (libc::P_PID.into(), libc::WNOHANG.into());
    let ended = (libc::WEXITED | libc::WNOHANG).into();
    let by_number = [
        (libc::SYS_kill, [own, 0, 0, 0, 0, 0]),
        (libc::SYS_wait4, [own, 0, none, 0, 0, 0]),
        (libc::SYS_waitid, [kind, own, 0, ended, 0, 0]),
        (libc::SYS_pidfd_open, [own, 0, 0, 0, 0, 0]),
    ];
    // SAFETY: `gettid` has no precondition.
    let thread = u32::try_from(unsafe { libc::gettid() }).expect("a thread's id is positive");
    let (tell, told) = std::sync::mpsc::channel();
    let calls = by_number.map(|(call, _)| call);
    drop(hearing(&calls, move |_, notice| {
        if notice.pid == thread {
            let _ = tell.send((notice.data.nr.into(), notice.data.args[0]));
        }
        continued()
    }));
    let (ended, [out, err], left) = kept("inner", Duration::from_secs(60));
    let met: Vec<(libc::c_long, u64)> = told.try_iter().collect();
    for (call, words) in by_number {
        // SAFETY: each of the calls takes its words by value and reads a null address as absent.
        unsafe { raw(call, words) };
    }
    let behind: Vec<_> = told.try_iter().collect();
    assert!(
        passed(&ended, &out, &left),
        "premise: the inner leg passes: {ended:?}, {left:?}\n{out}\n{err}"
    );
    let through = (libc::SYS_waitid, u64::from(libc::P_PIDFD));
    assert!(
        !met.is_empty() && met.iter().all(|call| *call == through),
        "the calls of the case's thread, each with its first word: {met:?}"
    );
    assert_eq!(
        behind,
        by_number.map(|(call, words)| (call, words[0].cast_unsigned())),
        "the case's own calls by a number"
    );
}

/// A call whose process ends ahead of the call's answer takes no answer: the kernel refuses it. Here a
/// child is killed inside a reported call, and the answer is sent once the child has ended. A listener
/// that ended at that refusal would close its descriptor, and the kernel fails each later reported call
/// with `ENOSYS`, so the filtered thread's own call behind it has to read its session. The one unit is
/// of that call, and the two calls take the indexes 0 and 1. Behind the filtered thread's end the
/// channel ends, which is the listener's end: a listener that went on behind the last filtered thread
/// would hold the channel open.
///
/// The kill and the poll by a number are of a child that is inside its call, in a leg.
#[test]
fn a_listener_outlives_a_call_whose_process_was_killed_and_ends_with_the_last_filtered_thread() {
    use rustix::process::{Pid, Signal, getsid, kill_process};
    own_leg!();
    let filtered = std::thread::spawn(|| {
        let ahead = getsid(None);
        // SAFETY: `gettid` has no precondition.
        let own = u32::try_from(unsafe { libc::gettid() }).expect("a thread's id is positive");
        let (tell, indexes) = std::sync::mpsc::channel();
        let answers = hearing(&[libc::SYS_getsid], move |index, notice| {
            let _ = tell.send(index);
            if notice.pid != own {
                let child = Pid::from_raw(notice.pid.cast_signed()).expect("a positive id");
                kill_process(child, Signal::KILL).expect("premise: the child takes the signal");
                let ended = libc::WEXITED | libc::WNOWAIT;
                while matches!(waitid(libc::P_PID, notice.pid, ended), Ok(None)) {
                    std::thread::sleep(Duration::from_millis(1));
                }
            }
            continued()
        });
        let mut child = Command::new("true");
        // SAFETY: between fork and exec the child makes the one `getsid` call, which is
        // async-signal-safe and touches no memory.
        unsafe { child.pre_exec(|| Ok(getsid(None).map(drop)?)) };
        let ended = child.status().expect("premise: the child starts");
        (answers, indexes, ended, ahead, getsid(None))
    });
    let (answers, indexes, ended, ahead, behind) =
        filtered.join().expect("the filtered thread ends");
    let killed = std::os::unix::process::ExitStatusExt::signal(&ended) == Some(libc::SIGKILL);
    assert!(
        killed,
        "premise: the child is killed inside its call: {ended}"
    );
    assert_eq!(behind, ahead, "the call behind the one that took no answer");
    let mut units = 0;
    let end = loop {
        match answers.recv_timeout(Duration::from_secs(10)) {
            Ok(()) => units += 1,
            Err(end) => break end,
        }
    };
    let disconnected = std::sync::mpsc::RecvTimeoutError::Disconnected;
    assert_eq!(
        (units, end),
        (1, disconnected),
        "the units and the channel's end"
    );
    let indexes: Vec<usize> = indexes.try_iter().collect();
    assert_eq!(indexes, [0, 1], "the indexes of the two calls");
}

/// A listener answers the open of `/proc`, or of a record, with the number of a pipe the case
/// holds. The reader owns that number ahead of its checks, so the refusal of a number that
/// names another file than the opened name closes it.
#[test]
fn an_answered_open_that_names_a_held_pipe_is_refused_and_closes_that_number() {
    use std::os::fd::IntoRawFd;
    let leg = own_leg!("root", "record");
    let call = if leg == "root" {
        libc::SYS_openat
    } else {
        libc::SYS_openat2
    };
    let (reader, _writer) = piped();
    let held = reader.into_raw_fd();
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
    let answers = answering(call, move |index| match index {
        0 => value(held.into()),
        _ => continued(),
    });
    let refused = opened(own);
    let left = closed(held);
    let answered = answers.recv_timeout(Duration::from_secs(10));
    assert!(answered.is_ok(), "premise: the listener answered the open");
    let refused = refused.expect_err("an open answered with a held number passes");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    let told = format!("returned {held}, which is refused");
    assert!(refused.to_string().contains(&told), "{leg}: {refused}");
    assert!(
        left,
        "{leg}: the refused open left the returned number {held} open"
    );
}

#[test]
fn an_answered_open_that_names_no_descriptor_is_refused_ahead_of_its_adoption() {
    let leg = own_leg!("root", "record");
    let call = if leg == "root" {
        libc::SYS_openat
    } else {
        libc::SYS_openat2
    };
    let (reader, _writer) = piped();
    // SAFETY: `F_DUPFD_CLOEXEC` takes the descriptor and the least number by value.
    let dead = unsafe { libc::fcntl(reader.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 1000) };
    assert!(
        dead >= 1000,
        "premise: the pipe is duplicated at a high number"
    );
    // SAFETY: `dead` is the descriptor the duplication just returned, which this case alone
    // holds.
    let shut = unsafe { libc::close(dead) };
    assert_eq!(shut, 0, "premise: the duplicate closes");
    assert!(closed(dead), "premise: the number names no descriptor");
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
    let answers = answering(call, move |index| match index {
        0 => value(dead.into()),
        _ => continued(),
    });
    let refused = opened(own);
    let answered = answers.recv_timeout(Duration::from_secs(10));
    assert!(answered.is_ok(), "premise: the listener answered the open");
    let refused = refused.expect_err("an open answered with a number of no descriptor passes");
    assert_eq!(
        refused.kind(),
        io::ErrorKind::InvalidData,
        "{leg}: {refused}"
    );
    let told = format!("returned {dead}, which names no open descriptor");
    assert!(refused.to_string().contains(&told), "{leg}: {refused}");
    assert!(
        closed(dead),
        "{leg}: the refusal left a descriptor at {dead}"
    );
}

/// Sets the process's limit of descriptors so that it can open `free` more and no other: a new
/// descriptor takes the lowest number that is free. The limit stands below the numbers that
/// [`open_descriptors`] reads, so a descriptor that the process gets meanwhile is counted.
fn room_for(free: usize) {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let last = (0..1024).filter(|&number| closed(number)).nth(free - 1);
    let last = last.expect("premise: free numbers below 1024");
    let limit = Rlimit {
        current: Some(u64::try_from(last).expect("a number is positive") + 1),
        ..getrlimit(Resource::Nofile)
    };
    setrlimit(Resource::Nofile, limit).expect("premise: the limit is set");
}

/// Sends `count` descriptors of `handle` and `bytes` in one message over `socket`.
fn message_sent(socket: &UnixDatagram, handle: libc::c_int, count: usize, bytes: &[u8]) {
    #[repr(C)]
    struct Many {
        header: libc::cmsghdr,
        handles: [libc::c_int; 4],
    }
    // SAFETY: `Many` holds integers alone, and `msghdr` integers and pointers alone, so all-zero
    // bytes are a value of each.
    let (mut many, mut message): (Many, libc::msghdr) = unsafe { std::mem::zeroed() };
    let length = u32::try_from(count * size_of::<libc::c_int>()).expect("the length fits");
    // SAFETY: `CMSG_LEN` adds the header's length to its argument and reads no memory.
    many.header.cmsg_len = unsafe { libc::CMSG_LEN(length) } as _;
    many.header.cmsg_level = libc::SOL_SOCKET;
    many.header.cmsg_type = libc::SCM_RIGHTS;
    many.handles = [handle; 4];
    let mut part = libc::iovec {
        iov_base: bytes.as_ptr().cast_mut().cast(),
        iov_len: bytes.len(),
    };
    message.msg_iov = &raw mut part;
    message.msg_iovlen = 1;
    if count > 0 {
        message.msg_control = (&raw mut many).cast();
        message.msg_controllen = size_of::<Many>() as _;
    }
    // SAFETY: `sendmsg` reads `message`, `part`, `bytes` and `many`, which all live through the call.
    let sent = unsafe { libc::sendmsg(socket.as_raw_fd(), &raw const message, 0) };
    assert_eq!(
        usize::try_from(sent).ok(),
        Some(bytes.len()),
        "premise: the message is sent: {}",
        io::Error::last_os_error()
    );
}

/// [`received`] takes a message of one descriptor and nothing else, and leaves no descriptor of a
/// message that it refuses: of two, which both fit the room of its buffer, of three, where the kernel
/// cuts the third, of two where the process has one number left, so that one comes with the mark of a
/// cut alone, and of one beside a byte, which the kernel cuts as well.
#[test]
fn a_message_that_is_no_handle_alone_is_refused_and_leaves_no_descriptor() {
    own_leg!();
    let (reader, _writer) = piped();
    let pipe = identity(reader.as_raw_fd()).expect("premise: the pipe's read end reads");
    let rows: [(usize, &[u8], usize, bool); 6] = [
        (1, b"", 4, true),
        (0, b"", 4, false),
        (2, b"", 4, false),
        (3, b"", 4, false),
        (2, b"", 1, false),
        (1, b"k", 4, false),
    ];
    for (count, bytes, free, whole) in rows {
        room_for(4);
        let (socket, peer) = UnixDatagram::pair().expect("premise: a socket pair");
        message_sent(&peer, reader.as_raw_fd(), count, bytes);
        room_for(free);
        let before = open_descriptors();
        let taken = received(&socket).map(|handle| identity(handle.as_raw_fd()).ok());
        let after = open_descriptors();
        let expected = if whole {
            Ok(Some(pipe))
        } else {
            Err(io::ErrorKind::InvalidData)
        };
        let row = format!("{count} descriptors and {bytes:?}, with room for {free}");
        assert_eq!(taken.map_err(|error| error.kind()), expected, "{row}");
        assert_eq!(after, before, "{row}: the count of open descriptors");
    }
}

/// Gives [`Pinned::handed`] `held`, which is no handle on the process `id`, and requires that it is
/// refused and closed. A handle on that process passes right ahead of it, so the reads of `/proc` that
/// both share hold, and the refusal is of `held` itself. A caller runs in a process of its own, where
/// no other case takes the closed number.
fn refused_and_closed(id: u32, held: OwnedFd) {
    let own = opened(libc::pid_t::try_from(id).expect("a process id fits pid_t"));
    let own = own.and_then(|own| Pinned::handed(id, own));
    own.expect("premise: a handle on the process passes")
        .released();
    let number = held.as_raw_fd();
    let refused = Pinned::handed(id, held).map(Pinned::released);
    let left = closed(number);
    let refused = refused.expect_err("a descriptor that is no handle on the process is pinned");
    assert_eq!(refused.kind(), io::ErrorKind::InvalidData, "{refused}");
    assert!(left, "the refusal left the descriptor {number} open");
}

/// The other child ends with status 0 at the end of its standard input, which its wait closes. A
/// refusal that drops an armed pin sends it `SIGKILL` ahead of that, and its status names the signal. So
/// does a start that signals through the handle that it refuses: a filter answers the open of that
/// start's child with the number of a handle on the other child, which the child then sends. A hook of
/// the case tells the filter by a call of `setsid` that the next open is that one: in the library's test
/// executable a forked child opens itself once ahead of its hooks.
#[test]
fn a_handle_on_another_child_than_the_id_names_is_refused_and_closed() {
    own_leg!();
    let [named, mut other] = [(); 2].map(|()| {
        let child = Command::new("/bin/sh")
            .args(["-c", "read line; exit 0"])
            .stdin(Stdio::piped())
            .spawn();
        child.expect("premise: the shell starts")
    });
    let id = libc::pid_t::try_from(other.id()).expect("a process id fits pid_t");
    let held = opened(id).expect("premise: a child's pidfd is owned");
    let sent = held.try_clone().expect("premise: a second handle");
    refused_and_closed(named.id(), held);
    let (number, mut hooked) = (sent.as_raw_fd(), false);
    let calls = [libc::SYS_setsid, libc::SYS_pidfd_open];
    drop(hearing(&calls, move |_, notice| {
        let open = libc::c_long::from(notice.data.nr) == libc::SYS_pidfd_open;
        hooked |= !open;
        if open && hooked {
            value(number.into())
        } else {
            continued()
        }
    }));
    let mut command = Command::new("sleep");
    command.arg("60");
    // SAFETY: between fork and exec the child makes the one `setsid` call, which is async-signal-safe.
    unsafe { command.pre_exec(|| Ok(rustix::process::setsid().map(drop)?)) };
    let refused = started(command).map(|(_, pin)| pin.pid);
    let refused = refused.map_err(|error| error.kind());
    assert_eq!(refused, Err(io::ErrorKind::InvalidData), "a start with it");
    let status = other.wait().expect("the other child is reaped");
    assert!(status.success(), "the other child ended with {status}");
}

#[test]
fn a_pipe_in_a_handle_s_place_is_refused_and_closed() {
    own_leg!();
    let (reader, _writer) = piped();
    refused_and_closed(std::process::id(), reader.into());
}

#[test]
fn a_status_call_that_writes_nothing_leaves_a_held_pipe_open() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    own_leg!();
    let (reader, mut writer) = piped();
    let held = reader.as_raw_fd();
    let seen = |file: &fs::File| file.metadata().map(|status| (status.dev(), status.ino()));
    let before = seen(&reader).expect("premise: the pipe's read end reads");
    status_answered(0);
    let refused = identifies("openat", held, libc::AT_FDCWD, c"/proc", None);
    let refused = refused.map_err(|error| error.kind());
    let after = seen(&reader).map_err(|error| error.to_string());
    let wrote = writer.write_all(b"k");
    let mut byte = [0_u8; 1];
    // SAFETY: `read` writes at most one byte into `byte`, which lives through the call.
    let read = unsafe { libc::read(held, byte.as_mut_ptr().cast(), 1) };
    assert_eq!(
        refused,
        Err(io::ErrorKind::InvalidData),
        "the number is refused"
    );
    assert_eq!(after, Ok(before), "the held pipe {held} stands");
    assert!(wrote.is_ok(), "the pipe takes a byte: {wrote:?}");
    assert_eq!((read, byte), (1, *b"k"), "the number reads the pipe");
}

#[test]
fn a_number_on_another_device_than_the_root_fails_the_check_and_stands() {
    let mut scratch = Scratch::made("device");
    scratch.file("record", b"record").expect("a file is made");
    let top = scratch.top.as_raw_fd();
    let flags = libc::O_RDONLY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `openat` reads the NUL-terminated literal and takes its flags by value.
    let number = unsafe { libc::openat(top, c"record".as_ptr(), flags) };
    assert!(number > 0, "premise: {}", io::Error::last_os_error());
    // SAFETY: `from_raw_fd` requires exclusive ownership of `number`, which `openat` returned.
    let file = unsafe { fs::File::from_raw_fd(number) };
    let before = identity(number).expect("premise: the file reads");
    let root = proc_root().expect("premise: /proc opens");
    let (device, _) = identity(root.as_raw_fd()).expect("premise: the root reads");
    let refused = identifies("openat2", number, top, c"record", Some(device));
    let refused = refused.map_err(|error| error.to_string());
    let after = identity(number).map_err(|error| error.to_string());
    drop(file);
    let removed = scratch.removed().map_err(|error| error.to_string());
    assert_ne!(before.0, device, "premise: the file stands outside /proc");
    let told = refused.expect_err("a number on another device passes the check");
    assert!(told.contains("another device than the held root"), "{told}");
    assert_eq!(after, Ok(before), "the number {number} stands");
    assert_eq!(removed, Ok(()), "the guard removes what it made");
}

/// A refused status call of the number an open returned closes that number. The filter refuses
/// the status of a descriptor number alone, so each open of a record and of `/proc` passes the
/// status of its name, opens, and fails at the status of the opened number.
#[test]
fn a_refused_status_of_an_opened_number_leaves_no_descriptor_open() {
    own_leg!();
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
    let root = proc_root().expect("premise: /proc opens");
    number_status_refused(root.as_raw_fd());
    let kept = identity(root.as_raw_fd()).map(drop);
    let named = looked_up(libc::AT_FDCWD, c"/proc").map(drop);
    let before = open_descriptors();
    let refusals: Vec<_> = (0..64)
        .flat_map(|_| {
            let record = proc_record(&root, "thread-self/status", STATUS_BOUND).map(drop);
            [record, opened(own).map(drop)]
        })
        .map(|refused| refused.map_err(|error| error.kind()))
        .collect();
    let after = open_descriptors();
    let kind = io::ErrorKind::PermissionDenied;
    assert!(kept.is_ok(), "premise: the held root reads: {kept:?}");
    assert!(named.is_ok(), "premise: a name's status passes: {named:?}");
    assert_eq!(refusals, vec![Err(kind); 128], "each open is refused");
    assert_eq!(after, before, "the refused status calls left numbers open");
}

#[test]
fn a_refused_status_of_a_name_opens_no_descriptor() {
    own_leg!();
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
    status_answered(libc::EPERM);
    let before = open_descriptors();
    let refusals: Vec<_> = (0..64)
        .map(|_| opened(own).map(drop).map_err(|error| error.kind()))
        .collect();
    let after = open_descriptors();
    let kind = io::ErrorKind::PermissionDenied;
    assert_eq!(refusals, vec![Err(kind); 64], "each call is refused");
    assert_eq!(after, before, "the refused calls changed the count");
}

#[test]
fn a_refused_open_leaves_the_count_of_open_descriptors_unchanged() {
    let leg = own_leg!("content", "root", "record");
    let (reader, _writer) = piped();
    let held = reader.as_raw_fd();
    let pipe = identity(held).expect("premise: the pipe's read end reads");
    let own = libc::pid_t::try_from(std::process::id()).expect("a process id fits pid_t");
    let (answers, each, kind) = match leg.as_str() {
        "content" => (
            answering(libc::SYS_pidfd_open, move |_| value(held.into())),
            1,
            io::ErrorKind::InvalidData,
        ),
        "root" => (
            answering(libc::SYS_fstatfs, |_| failure(libc::EPERM)),
            1,
            io::ErrorKind::PermissionDenied,
        ),
        _ => (
            answering(libc::SYS_fstatfs, |index| match index % 2 {
                0 => continued(),
                _ => failure(libc::EPERM),
            }),
            2,
            io::ErrorKind::PermissionDenied,
        ),
    };
    let before = open_descriptors();
    let refusals: Vec<_> = (0..64)
        .map(|_| opened(own).map(drop).map_err(|error| error.kind()))
        .collect();
    let after = open_descriptors();
    let answered = (0..64 * each)
        .filter(|_| answers.recv_timeout(Duration::from_secs(10)).is_ok())
        .count();
    assert_eq!(
        answered,
        64 * each,
        "premise: the listener answered each call"
    );
    assert_eq!(refusals, vec![Err(kind); 64], "{leg}: each call is refused");
    assert_eq!(after, before, "{leg}: the refused calls changed the count");
    assert_eq!(
        identity(held).ok(),
        Some(pipe),
        "{leg}: the held pipe stands"
    );
}
