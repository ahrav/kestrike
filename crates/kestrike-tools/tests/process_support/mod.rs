//! Process records and held processes for the cases of the library's and the tools' test executables.
//!
//! A case reads a marker its stand-in wrote through [`marker`], which opens the file once without
//! blocking, requires a regular file and bounds its size. It names a process it may signal by a
//! [`Pinned`], a pidfd: one opened on a child the case holds unreaped, or one opened on a published id
//! and confirmed by the case's token in that process's environment. A signal through the pidfd reaches
//! that process alone, even if the kernel reassigns its PID. A case polls a child it holds
//! unreaped through [`report`], which makes one nonblocking `waitid` call and returns `None` when
//! `waitid` succeeds with no report.

#![cfg(target_os = "linux")]

use std::ffi::{CStr, OsStr};
use std::fs;
use std::io::{self, Read};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;
use std::process::Child;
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
    // SAFETY: all-zero bytes are a valid `siginfo_t`, which `waitid` writes into alone; with
    // `WNOHANG` it leaves the process id 0 there while the child has nothing to report.
    let (found, pid, code, status) = unsafe {
        let mut info: libc::siginfo_t = std::mem::zeroed();
        let found = libc::waitid(libc::P_PID, id, &mut info, options | libc::WNOHANG);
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
    if pid < 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{pid} is no id of one process"),
        ));
    }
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
    /// lived across the read kept its id, so the record read was its own.
    ///
    /// # Errors
    ///
    /// `wrote` propagates the errors of [`Stat::read`].
    pub(crate) fn wrote(&self, record: &Stat) -> io::Result<bool> {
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
        // SAFETY: `pidfd_send_signal` with a null `siginfo` and zero flags sends `signal` to the
        // process that the pidfd `self.held` names.
        let sent = unsafe {
            raw(
                libc::SYS_pidfd_send_signal,
                [
                    libc::c_long::from(self.held.as_raw_fd()),
                    libc::c_long::from(signal),
                    0,
                    0,
                    0,
                    0,
                ],
            )
        };
        if sent == 0 {
            return Ok(true);
        }
        let error = io::Error::last_os_error();
        if error.raw_os_error() == Some(libc::ESRCH) {
            return Ok(false);
        }
        Err(error)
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
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "read line; exit 0"])
        .stdin(std::process::Stdio::piped())
        .spawn()
        .expect("the shell starts");
    Pinned::child(&child).released();
    drop(child.stdin.take());
    let begun = Instant::now();
    let status = loop {
        if let Some(status) = child.try_wait().expect("the shell is polled") {
            break status;
        }
        if begun.elapsed() >= Duration::from_secs(30) {
            let _ = child.kill();
            let _ = child.wait();
            panic!("the shell ends at the end of its standard input");
        }
        std::thread::sleep(Duration::from_millis(5));
    };
    assert!(status.success(), "the released shell ended with {status}");
}

#[test]
fn a_pin_tells_its_process_s_stat_record_from_one_of_another_field_or_of_an_ended_process() {
    let mut child = std::process::Command::new("/bin/sh")
        .args(["-c", "read line; exit 0"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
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
    let begun = Instant::now();
    while !pin.ended() && begun.elapsed() < Duration::from_secs(30) {
        std::thread::sleep(Duration::from_millis(1));
    }
    let ended = Stat::read(pin.pid).ok().flatten();
    let unreaped = pin.wrote(&own).ok();
    child.wait().expect("the shell is reaped");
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

/// `Reaped` attempts to kill and reap its child on drop, including during unwinding.
struct Reaped(Child);

impl Drop for Reaped {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// [`opened`] owns a pidfd of a child and of a live process that is no child, and refuses an id
/// below 1. The test bind-mounts a directory containing the copied `fdinfo` record over
/// `/proc/thread-self/fdinfo`, and a copy of the caller's status over that status, in a mount
/// namespace of its own: a read by path takes each copy, and the reads beneath the held `/proc`
/// refuse each with `EXDEV`. The test bind-mounts a copy of a carrier's environment, which holds
/// the token, over the `environ` record of a child that holds none: [`Pinned::carrying`] pins the
/// carrier and refuses the child with `EXDEV` while the child's pidfd still opens. The case skips
/// the namespace legs on a host where `unshare` cannot make a user and a mount namespace.
#[test]
fn a_pidfd_is_owned_only_through_records_beneath_the_held_proc() {
    use std::process::{Command, Stdio};
    const CARRIED: &str = "KESTRIKE_PROCESS_SUPPORT_CARRIED";
    let module = module_path!()
        .split_once("::")
        .map_or("", |(_, module)| module);
    let id = format!("{module}::a_pidfd_is_owned_only_through_records_beneath_the_held_proc");
    let child = Command::new("sleep")
        .arg("60")
        .stdin(Stdio::null())
        .spawn()
        .expect("premise: `sleep` starts");
    let child = Reaped(child);
    let pid = libc::pid_t::try_from(child.0.id()).expect("a process id fits pid_t");
    if std::env::var(MOUNTED).ok().as_deref() != Some(id.as_str()) {
        for none in [0, -1] {
            let refused = opened(none).expect_err("an id of no one process gives a pidfd");
            assert_eq!(refused.kind(), io::ErrorKind::InvalidInput, "{refused}");
        }
        let held = opened(pid);
        // SAFETY: `getppid` takes no argument.
        let parent = opened(unsafe { libc::getppid() });
        drop(child);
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
        .spawn()
        .expect("premise: `sleep` starts");
    let carrier = Reaped(carrier);
    let carrying = libc::pid_t::try_from(carrier.0.id()).expect("a process id fits pid_t");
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
    drop(carrier);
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
    drop(child);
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

/// Names the leg that a filtered case runs in a process of its own.
const ANSWERED: &str = "KESTRIKE_PROCESS_SUPPORT_ANSWERED";

/// How long a listener answers reported calls. At the bound it closes, and the kernel fails
/// each later reported call with `ENOSYS`, so a filtered thread ends.
const LISTENS: Duration = Duration::from_secs(30);

/// In a process that [`ANSWERED`] marks, `leg` returns the leg to run. Otherwise it runs the
/// case `name` once per leg in a child of the test executable, each within 60 seconds, and
/// returns `None`.
fn leg(name: &str, legs: &[&str]) -> Option<String> {
    use std::process::{Command, Stdio};
    if let Some(leg) = std::env::var_os(ANSWERED) {
        return Some(leg.to_string_lossy().into_owned());
    }
    let module = module_path!()
        .split_once("::")
        .map_or("", |(_, module)| module);
    let id = format!("{module}::{name}");
    for leg in legs {
        let mut child = Command::new(std::env::current_exe().expect("the test executable"))
            .args(["--exact", &id, "--nocapture", "--test-threads=1"])
            .env(ANSWERED, leg)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("premise: the test executable starts");
        let begun = Instant::now();
        while child.try_wait().expect("the child is polled").is_none() {
            if begun.elapsed() >= Duration::from_secs(60) {
                let _ = child.kill();
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        let output = child.wait_with_output().expect("the child is reaped");
        assert!(
            output.status.success()
                && String::from_utf8_lossy(&output.stdout).contains("test result: ok. 1 passed;"),
            "the leg {leg}: {output:?}"
        );
    }
    None
}

/// The reported call returns `val`, and the kernel does not run it.
pub(crate) fn value(val: i64) -> libc::seccomp_notif_resp {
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

fn filtered(call: libc::c_long, action: u32, flags: libc::c_long) -> io::Result<libc::c_long> {
    let call = u32::try_from(call).expect("a system call number");
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        statement(libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K, 1, 0, call),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
        statement(libc::BPF_RET, 0, 0, action),
    ];
    installed(&mut filter, flags)
}

/// Installs `filter` on the calling thread and returns what `seccomp` returns. A `pre_exec` hook can call
/// it: it makes two system calls, and it neither formats nor allocates.
///
/// # Errors
///
/// The kernel refuses one of the two calls.
fn installed(filter: &mut [libc::sock_filter], flags: libc::c_long) -> io::Result<libc::c_long> {
    let program = libc::sock_fprog {
        len: u16::try_from(filter.len()).expect("the filter's length fits"),
        filter: filter.as_mut_ptr(),
    };
    let (set, unused): (libc::c_ulong, libc::c_ulong) = (1, 0);
    // SAFETY: `PR_SET_NO_NEW_PRIVS` takes its arguments by value.
    let unprivileged =
        unsafe { libc::prctl(libc::PR_SET_NO_NEW_PRIVS, set, unused, unused, unused) };
    if unprivileged != 0 {
        return Err(io::Error::last_os_error());
    }
    let mode = u64::from(libc::SECCOMP_SET_MODE_FILTER);
    let mode = libc::c_long::try_from(mode).expect("the mode fits");
    let read = (&raw const program) as usize as libc::c_long;
    // SAFETY: `seccomp` reads `program` and the statements of `filter`, which both live through
    // the call.
    let answer = unsafe { raw(libc::SYS_seccomp, [mode, flags, read, 0, 0, 0]) };
    if answer < 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(answer)
}

/// `call_answered` installs on the calling thread a filter that answers each call of number
/// `call` with `errno`.
///
/// # Panics
///
/// `call_answered` panics if `errno` is negative or the kernel refuses the filter.
pub(crate) fn call_answered(call: libc::c_long, errno: libc::c_int) {
    try_call_answered(call, errno).unwrap_or_else(|error| panic!("premise: {error}"));
}

/// `try_call_answered` is [`call_answered`] for a `pre_exec` hook. The hook returns the kernel's refusal of
/// the filter, and `spawn` reports it to the case. A panic there would write its message to the child's
/// standard error ahead of its abort, and over a full pipe that write holds the child, and the case in
/// `spawn`, for good.
///
/// # Errors
///
/// The kernel refuses the filter.
///
/// # Panics
///
/// `try_call_answered` panics if `errno` is negative.
pub(crate) fn try_call_answered(call: libc::c_long, errno: libc::c_int) -> io::Result<()> {
    let action = libc::SECCOMP_RET_ERRNO | u32::try_from(errno).expect("an errno");
    filtered(call, action, 0).map(drop)
}

/// Loads the low 32 bits of the call's argument `place`, counted from 0. `seccomp_data` holds each
/// argument as 8 bytes from offset 16. A big-endian target stores an argument's low word 4 bytes
/// further.
fn argument(place: u32) -> libc::sock_filter {
    let low = if cfg!(target_endian = "big") { 4 } else { 0 };
    let at = 16 + 8 * place + low;
    statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, at)
}

/// `argument_answered` installs on the calling thread a filter that answers with `errno` each call
/// of number `call` whose argument `place`, counted from 0, holds `word` in its low 32 bits, and
/// lets every other call through. A `pre_exec` hook can call it, as [`try_call_answered`].
///
/// # Errors
///
/// The kernel refuses the filter. An `errno` outside 1 to 4095, the numbers that the kernel returns as an
/// error, is refused as well, with no filter installed: under an answer of 0, which is what the filter's
/// action holds of 65536 too, the call would read as one that succeeded, while the kernel ran none.
pub(crate) fn argument_answered(
    call: libc::c_long,
    place: u32,
    word: u32,
    errno: libc::c_int,
) -> io::Result<()> {
    let call = u32::try_from(call).expect("a system call number");
    let Some(errno) = u32::try_from(errno)
        .ok()
        .filter(|errno| (1..=4095).contains(errno))
    else {
        return Err(io::ErrorKind::InvalidInput.into());
    };
    let answer = libc::SECCOMP_RET_ERRNO | errno;
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        statement(equal, 0, 3, call),
        argument(place),
        statement(equal, 0, 1, word),
        statement(libc::BPF_RET, 0, 0, answer),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    installed(&mut filter, 0).map(drop)
}

/// The system call that the C library's `poll` makes.
#[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "arm"))]
pub(crate) const POLL: libc::c_long = libc::SYS_poll;
#[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "arm")))]
pub(crate) const POLL: libc::c_long = libc::SYS_ppoll;

/// `polls_refused` has the kernel answer each `poll` of the calling thread, and of what it starts, with
/// `EINVAL`, and holds that the C library's `poll` meets that answer. A write behind such a `poll` is made at
/// once, as behind a `poll` that reported room which another writer took. A `pre_exec` hook can call it, as
/// [`try_call_answered`].
///
/// # Errors
///
/// The kernel refuses the filter, or the C library's `poll` does not return `EINVAL` behind it, as where it
/// makes another call than [`POLL`], which is `ENOSYS`.
pub(crate) fn polls_refused() -> io::Result<()> {
    try_call_answered(POLL, libc::EINVAL)?;
    // SAFETY: with a count of 0 `poll` reads no entry, and with a timeout of 0 it returns at once.
    let polled = unsafe { libc::poll(std::ptr::null_mut(), 0, 0) };
    if polled != -1 || io::Error::last_os_error().raw_os_error() != Some(libc::EINVAL) {
        return Err(io::Error::from_raw_os_error(libc::ENOSYS));
    }
    Ok(())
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
    let equal = libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K;
    let empty = u32::try_from(libc::AT_EMPTY_PATH).expect("the flag fits");
    let refusal = libc::SECCOMP_RET_ERRNO | u32::try_from(libc::EPERM).expect("an errno");
    let mut filter = [
        statement(libc::BPF_LD | libc::BPF_W | libc::BPF_ABS, 0, 0, 0),
        statement(equal, 3, 0, number(libc::SYS_fstat)),
        statement(equal, 0, 5, number(STATUS_AT)),
        argument(3),
        statement(equal, 0, 3, empty),
        argument(0),
        statement(equal, 1, 0, kept.cast_unsigned()),
        statement(libc::BPF_RET, 0, 0, refusal),
        statement(libc::BPF_RET, 0, 0, libc::SECCOMP_RET_ALLOW),
    ];
    installed(&mut filter, 0).unwrap_or_else(|error| panic!("premise: {error}"));
}

/// `answering` installs on the calling thread a filter that reports each call of number `call`
/// to a listener. A thread started ahead of the installation sends, for each reported call,
/// the response `answer` gives for the call's index, and then one unit to the returned receiver.
pub(crate) fn answering(
    call: libc::c_long,
    mut answer: impl FnMut(usize) -> libc::seccomp_notif_resp + Send + 'static,
) -> std::sync::mpsc::Receiver<()> {
    answering_notice(call, 0, move |index, _| answer(index))
}

/// The flags of the filter that [`room_reported`] installs.
const ROOM_FLAGS: libc::c_ulong =
    libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;

/// Whether the kernel takes a filter with [`ROOM_FLAGS`], as Linux does since 5.19. The question names no
/// filter, so none is installed: a kernel that knows the flags fails to read it, and another refuses them
/// ahead of that.
fn takes_room_flags() -> bool {
    let mode = libc::c_long::from(libc::SECCOMP_SET_MODE_FILTER);
    let flags = libc::c_long::try_from(ROOM_FLAGS).expect("the flags");
    // SAFETY: `seccomp` with a null program reads nothing and installs nothing.
    let answer = unsafe { raw(libc::SYS_seccomp, [mode, flags, 0, 0, 0, 0]) };
    answer < 0 && io::Error::last_os_error().raw_os_error() == Some(libc::EFAULT)
}

/// Whether [`room_reported`] has no kernel to ask: the case that calls it ends as not run then.
pub(crate) fn no_room_reports() -> bool {
    let known = takes_room_flags();
    if !known {
        crate::restart::not_run("the kernel has no SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV");
    }
    !known
}

/// Has each `poll` of the calling thread report room at once, whatever its descriptors hold: `POLLOUT`
/// stands in the `revents` of each entry that asks for it, and the call returns the count of those.
/// `ahead` runs ahead of each report and gets the call's index. The returned receiver gets one unit for
/// each call, as [`answering`]'s does.
///
/// No signal but a fatal one ends such a `poll` ahead of its report once the listener has taken it, so the
/// entries that the report is written to stand until then.
///
/// # Panics
///
/// The kernel refuses the filter, as one before Linux 5.19 does, which knows no such wait. A case asks
/// [`no_room_reports`] first.
pub(crate) fn room_reported(
    mut ahead: impl FnMut(usize) + Send + 'static,
) -> std::sync::mpsc::Receiver<()> {
    let waits = libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
    answering_notice(POLL, waits, move |index, notice| {
        ahead(index);
        let place = usize::try_from(notice.data.args[0]).expect("an address");
        let count = usize::try_from(notice.data.args[1]).expect("a count of entries");
        let entries = std::ptr::with_exposed_provenance_mut::<libc::pollfd>(place);
        let mut room = 0;
        for at in 0..count {
            // SAFETY: the thread that called `poll` is one of this process, and under
            // `SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV` it waits for this answer until a signal ends the
            // whole process, so the `count` entries that it named stand, and nothing else reads or
            // writes them meanwhile.
            let entry = unsafe { &mut *entries.add(at) };
            entry.revents = entry.events & libc::POLLOUT;
            room += i64::from(entry.revents != 0);
        }
        value(room)
    })
}

/// Has the kernel refuse each `poll` of the calling thread that states a wait, and run each that states none.
/// The returned count is that of the refused ones.
///
/// # Panics
///
/// As [`room_reported`], whose wait of the thread for its answer this needs as well.
pub(crate) fn waiting_polls_refused() -> std::sync::Arc<std::sync::atomic::AtomicUsize> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    let refused = std::sync::Arc::new(AtomicUsize::new(0));
    let count = std::sync::Arc::clone(&refused);
    let waits = libc::SECCOMP_FILTER_FLAG_WAIT_KILLABLE_RECV;
    answering_notice(POLL, waits, move |_, notice| {
        #[cfg(any(target_arch = "x86_64", target_arch = "x86", target_arch = "arm"))]
        let stated = notice.data.args[2] != 0;
        #[cfg(not(any(target_arch = "x86_64", target_arch = "x86", target_arch = "arm")))]
        let stated = {
            let place = usize::try_from(notice.data.args[2]).expect("an address");
            // SAFETY: the C library's `poll` hands `ppoll` a null pointer or its own `timespec`, and the
            // thread waits for this answer until a signal ends the whole process, so that value stands.
            let wait =
                unsafe { std::ptr::with_exposed_provenance::<libc::timespec>(place).as_ref() };
            wait.is_none_or(|wait| (wait.tv_sec, wait.tv_nsec) != (0, 0))
        };
        if stated {
            count.fetch_add(1, Ordering::Relaxed);
            libc::seccomp_notif_resp {
                error: -libc::EINVAL,
                ..value(0)
            }
        } else {
            continued()
        }
    });
    refused
}

/// [`answering`] with an `answer` that gets the kernel's notice of the call as well, and with the filter
/// flags `further` beside the listener's own.
fn answering_notice(
    call: libc::c_long,
    further: libc::c_ulong,
    mut answer: impl FnMut(usize, &libc::seccomp_notif) -> libc::seccomp_notif_resp + Send + 'static,
) -> std::sync::mpsc::Receiver<()> {
    let (hand, taken) = std::sync::mpsc::channel::<OwnedFd>();
    let (told, answers) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let Ok(listener) = taken.recv_timeout(LISTENS) else {
            return;
        };
        let begun = Instant::now();
        for index in 0.. {
            let left = LISTENS.saturating_sub(begun.elapsed());
            let wait = libc::c_int::try_from(left.as_millis()).unwrap_or(libc::c_int::MAX);
            let mut reported = libc::pollfd {
                fd: listener.as_raw_fd(),
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: `reported` is one initialized `pollfd` that outlives the call.
            if unsafe { libc::poll(&raw mut reported, 1, wait) } != 1 {
                return;
            }
            // SAFETY: `seccomp_notif` holds integers alone, so all-zero bytes are a value of it.
            let mut notice: libc::seccomp_notif = unsafe { std::mem::zeroed() };
            let (receive, send) = (
                libc::SECCOMP_IOCTL_NOTIF_RECV,
                libc::SECCOMP_IOCTL_NOTIF_SEND,
            );
            // SAFETY: the `ioctl` writes `notice`, storage for one `seccomp_notif`.
            if unsafe { libc::ioctl(listener.as_raw_fd(), receive, &raw mut notice) } != 0 {
                return;
            }
            let mut response = answer(index, &notice);
            response.id = notice.id;
            // SAFETY: the `ioctl` reads `response`, which lives through the call.
            if unsafe { libc::ioctl(listener.as_raw_fd(), send, &raw mut response) } != 0 {
                return;
            }
            let _ = told.send(());
        }
    });
    let flags = libc::SECCOMP_FILTER_FLAG_NEW_LISTENER | further;
    let flags = libc::c_long::try_from(flags).expect("the flags");
    let listener = filtered(call, libc::SECCOMP_RET_USER_NOTIF, flags)
        .unwrap_or_else(|error| panic!("premise: the installation returns a listener: {error}"));
    let listener = libc::c_int::try_from(listener)
        .ok()
        .filter(|number| *number > 2)
        .expect("premise: the installation returns a listener");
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

/// A `pre_exec` hook whose filter the kernel refuses hands that refusal to `spawn`, also where the started
/// process has a full pipe that nobody reads as its standard error. The hook first has the kernel refuse
/// each `seccomp` call, so the filter behind it is refused. Where the host refuses that first filter the hook
/// returns `ENOTSUP`, and the case fails. A hook that panics there sleeps in the write of
/// its message, and `spawn` waits for it past the case's bound.
#[test]
fn a_hook_whose_filter_is_refused_returns_the_error_over_a_full_standard_error() {
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    let (_reader, mut writer) = piped();
    // SAFETY: `F_GETPIPE_SZ` takes the descriptor by value.
    let size = unsafe { libc::fcntl(writer.as_raw_fd(), libc::F_GETPIPE_SZ) };
    let size = usize::try_from(size).expect("the pipe has a size");
    writer
        .write_all(&vec![0; size])
        .expect("the pipe takes its size in bytes");
    let mut command = std::process::Command::new("/bin/true");
    command.stderr(writer);
    // SAFETY: both functions make system calls alone where an errno is no negative number, and neither
    // formats, allocates or touches memory that the parent shares.
    unsafe {
        command.pre_exec(|| {
            try_call_answered(libc::SYS_seccomp, libc::EPERM)
                .map_err(|_| io::Error::from_raw_os_error(libc::ENOTSUP))?;
            polls_refused()
        })
    };
    let (told, spawned) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let refusal = command
            .spawn()
            .map(drop)
            .map_err(|error| error.raw_os_error());
        let _ = told.send(refusal);
    });
    let refusal = spawned.recv_timeout(Duration::from_secs(20));
    assert_eq!(refusal, Ok(Err(Some(libc::EPERM))));
}

/// An answer that a caller would read as a success is refused, and no filter stands behind the refusal:
/// `getpgid` of the calling process still returns the group's id, where a filter with an answer of 0 would
/// have it return 0.
#[test]
fn an_answer_that_reads_as_a_success_is_refused_with_no_filter_installed() {
    for errno in [0, -libc::EPERM, 4096, 65536] {
        let refused =
            argument_answered(libc::SYS_getpgid, 0, 0, errno).map_err(|error| error.kind());
        assert_eq!(refused, Err(io::ErrorKind::InvalidInput), "{errno}");
        // SAFETY: `getpgid` takes a process id by value.
        assert!(unsafe { libc::getpgid(0) } > 0, "{errno}");
    }
}

/// Under [`waiting_polls_refused`] a `poll` that states no wait gets the kernel's own answer, and one that states
/// a wait, with or without an end, is refused and counted.
#[test]
fn a_poll_that_states_a_wait_is_refused_and_counted_and_another_runs() {
    if no_room_reports() {
        return;
    }
    let asked = std::thread::spawn(|| {
        let refused = waiting_polls_refused();
        let answers = [0, 20, -1].map(|wait| {
            // SAFETY: with a count of 0 `poll` reads no entry.
            let answer = unsafe { libc::poll(std::ptr::null_mut(), 0, wait) };
            (answer == -1).then(|| io::Error::last_os_error().raw_os_error())
        });
        (answers, refused.load(std::sync::atomic::Ordering::Relaxed))
    });
    let refusal = Some(Some(libc::EINVAL));
    let expected = ([None, refusal, refusal], 2);
    assert_eq!(asked.join().expect("the asking thread ends"), expected);
}

/// A kernel that refuses the flags of [`room_reported`]'s filter is told ahead of the filter. The case has the
/// kernel refuse them on a thread of its own, as one that does not know them.
#[test]
fn a_kernel_without_the_wait_of_a_reported_poll_is_told_ahead_of_its_filter() {
    let told = std::thread::spawn(|| {
        let flags = u32::try_from(ROOM_FLAGS).expect("the flags");
        argument_answered(libc::SYS_seccomp, 1, flags, libc::EINVAL)
            .expect("premise: the kernel takes the filter");
        takes_room_flags()
    });
    assert!(!told.join().expect("the asking thread ends"));
}

/// A `poll` that is reported to have room returns the count of the entries that ask for room and names
/// `POLLOUT` in each of them and in no other. The entries name the read end of an empty pipe, for which
/// the kernel reports neither room nor data. A signal reaches the polling thread behind the listener's
/// notice and ahead of its answer: under a filter that lets it end the call, `poll` returns `EINTR` and its
/// entries are gone when the report is written. The case runs in a process of its own, whose handler of that
/// signal no other case meets, with the signal unblocked, whatever the test runner blocks.
#[test]
fn a_poll_that_is_reported_to_have_room_names_it_in_each_entry_that_asks() {
    extern "C" fn nothing(_: libc::c_int) {}
    if no_room_reports()
        || leg(
            "a_poll_that_is_reported_to_have_room_names_it_in_each_entry_that_asks",
            &["signalled"],
        )
        .is_none()
    {
        return;
    }
    let handler = nothing as extern "C" fn(libc::c_int) as libc::sighandler_t;
    // SAFETY: the handler touches nothing, and this process runs the one case.
    let earlier = unsafe { libc::signal(libc::SIGWINCH, handler) };
    assert_ne!(earlier, libc::SIG_ERR, "{}", io::Error::last_os_error());
    // SAFETY: `sigemptyset` initializes the set, `sigaddset` adds one signal to it, and `pthread_sigmask`
    // reads it; a null old set makes it write nothing back. The polling thread below inherits the mask.
    let unblocked = unsafe {
        let mut set = std::mem::zeroed();
        libc::sigemptyset(&raw mut set);
        libc::sigaddset(&raw mut set, libc::SIGWINCH);
        libc::pthread_sigmask(libc::SIG_UNBLOCK, &raw const set, std::ptr::null_mut())
    };
    assert_eq!(unblocked, 0, "premise: the signal is unblocked");
    let (output, _input) = io::pipe().expect("a pipe is made");
    let polled = || {
        let mut entries = [libc::POLLOUT, libc::POLLIN].map(|events| libc::pollfd {
            fd: output.as_raw_fd(),
            events,
            revents: 0,
        });
        // SAFETY: `entries` holds two initialized `pollfd`s that outlive the call, and the count is 2.
        let count = unsafe { libc::poll(entries.as_mut_ptr(), 2, 0) };
        (count, entries.map(|entry| entry.revents))
    };
    assert_eq!(polled(), (0, [0, 0]), "premise: the kernel's own report");
    let reported = std::thread::scope(|scope| {
        let answered = scope.spawn(|| {
            // SAFETY: `pthread_self` takes no argument and always succeeds.
            let polling = unsafe { libc::pthread_self() } as usize;
            let _told = room_reported(move |_| {
                // SAFETY: the thread waits in its `poll` for this answer, so its handle names it.
                let sent =
                    unsafe { libc::pthread_kill(polling as libc::pthread_t, libc::SIGWINCH) };
                assert_eq!(sent, 0, "premise: the signal is sent");
                std::thread::sleep(Duration::from_millis(100));
            });
            polled()
        });
        answered.join().expect("the polling thread ends")
    });
    assert_eq!(reported, (1, [libc::POLLOUT, 0]));
}

/// A listener answers the open of `/proc`, or of a record, with the number of a pipe the case
/// holds. The reader owns that number ahead of its checks, so the refusal of a number that
/// names another file than the opened name closes it.
#[test]
fn an_answered_open_that_names_a_held_pipe_is_refused_and_closes_that_number() {
    use std::os::fd::IntoRawFd;
    let name = "an_answered_open_that_names_a_held_pipe_is_refused_and_closes_that_number";
    let Some(leg) = leg(name, &["root", "record"]) else {
        return;
    };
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
    let name = "an_answered_open_that_names_no_descriptor_is_refused_ahead_of_its_adoption";
    let Some(leg) = leg(name, &["root", "record"]) else {
        return;
    };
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

#[test]
fn a_status_call_that_writes_nothing_leaves_a_held_pipe_open() {
    use std::io::Write;
    use std::os::unix::fs::MetadataExt;
    let name = "a_status_call_that_writes_nothing_leaves_a_held_pipe_open";
    if leg(name, &["status"]).is_none() {
        return;
    }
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
    let name = "a_refused_status_of_an_opened_number_leaves_no_descriptor_open";
    if leg(name, &["status"]).is_none() {
        return;
    }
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
    let name = "a_refused_status_of_a_name_opens_no_descriptor";
    if leg(name, &["status"]).is_none() {
        return;
    }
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
    let name = "a_refused_open_leaves_the_count_of_open_descriptors_unchanged";
    let Some(leg) = leg(name, &["content", "root", "record"]) else {
        return;
    };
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
