//! Process records and held processes for the cases of the library's and the tools' test executables.
//!
//! A case reads a marker its stand-in wrote through [`marker`], which opens the file once without
//! blocking, requires a regular file and bounds its size. It names a process it may signal by a
//! [`Pinned`], a pidfd: one opened on a child the case holds unreaped, or one opened on a published id
//! and confirmed by the case's token in that process's environment. A signal through the pidfd reaches
//! that process alone, whatever became of its id.

#![cfg(target_os = "linux")]

use std::ffi::OsStr;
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

/// A seccomp filter's error answer can return 0 for a call that returns a descriptor number, and
/// descriptor 0 is one the process already holds, so `owned` refuses 0 and leaves it open.
fn owned(call: &str, returned: libc::c_long) -> io::Result<fs::File> {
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
    // SAFETY: `number` is the positive descriptor the open just returned, which this value alone
    // owns where the kernel answered the call.
    Ok(unsafe { fs::File::from_raw_fd(number) })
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
fn proc_root() -> io::Result<fs::File> {
    let flags = libc::O_PATH | libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC;
    // SAFETY: `open` reads the NUL-terminated literal and takes its flags by value.
    let root = unsafe { libc::open(c"/proc".as_ptr(), flags) };
    let root = owned("open", root.into())?;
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
/// a FIFO open without a writer.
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
    // SAFETY: `openat2` reads the NUL-terminated `path` and `how`, whose size the fourth word
    // gives; both live through the call, and `root` keeps its descriptor open across it.
    let file = unsafe {
        libc::syscall(
            libc::SYS_openat2,
            libc::c_long::from(root.as_raw_fd()),
            path.as_ptr(),
            &raw const how,
            size_of::<libc::open_how>(),
        )
    };
    let file = owned("openat2", file)?;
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
    if pid < 1 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{pid} is no id of one process"),
        ));
    }
    let root = proc_root()?;
    let device = own_namespace(&root)?;
    // SAFETY: `pidfd_open` takes both `pid` and its flags by value. The arguments are six long words
    // for musl's `syscall`; the kernel's `pidfd_open` reads the first two.
    let opened = unsafe {
        libc::syscall(
            libc::SYS_pidfd_open,
            libc::c_long::from(pid),
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
            0 as libc::c_long,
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
    Ok(unsafe { OwnedFd::from_raw_fd(opened) })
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
        let pid = libc::pid_t::try_from(child.id()).expect("a process id fits pid_t");
        match opened(pid) {
            Ok(held) => Self {
                pid,
                held,
                armed: true,
            },
            Err(error) => panic!("the child {pid} is pinned: {error}"),
        }
    }

    /// `carrying` opens a pidfd for `pid` through [`opened`], which requires that `/proc` shows `pid`
    /// for it, so the pidfd and `/proc/<pid>` name one process. It then reads `/proc/<pid>/environ` and returns
    /// the `Pinned` handle if an entry equals `name=value` and the pidfd then shows a process that has
    /// not exited. A process that lived across the read kept its id, so the environment read was its
    /// own. A living process inside `execve` shows an empty environment, so `carrying` reads again for
    /// up to [`TOKEN_WAIT`] while the entry is absent.
    ///
    /// # Errors
    ///
    /// `carrying` propagates the errors of [`opened`]. It returns `InvalidData` if the process has
    /// exited or the environment lacks `name=value` at the bound. On such a refusal, `carrying` drops
    /// only the `OwnedFd`. Only a successful `carrying` call returns a `Pinned` whose destructor
    /// sends `SIGKILL`.
    pub(crate) fn carrying(pid: libc::pid_t, name: &str, value: &OsStr) -> io::Result<Self> {
        let held = opened(pid)?;
        let refused = |what: &str| {
            io::Error::new(
                io::ErrorKind::InvalidData,
                format!("the process {pid} {what}"),
            )
        };
        let token = [name.as_bytes(), b"=", value.as_bytes()].concat();
        let begun = Instant::now();
        loop {
            let environ = fs::read(format!("/proc/{pid}/environ")).unwrap_or_default();
            let carried = environ.split(|&byte| byte == 0).any(|entry| entry == token);
            if exited(&held) {
                return Err(refused("has exited"));
            }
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
            libc::syscall(
                libc::SYS_pidfd_send_signal,
                libc::c_long::from(self.held.as_raw_fd()),
                libc::c_long::from(signal),
                0 as libc::c_long,
                0 as libc::c_long,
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

/// A blocking read-only open of the FIFO would wait for a writer. The ten-second timeout lets the test
/// fail if the FIFO open blocks. If that wait times out, the test opens the FIFO for writing without
/// blocking and closes it, again and again for up to twenty seconds, until the worker answers. That
/// open succeeds only once the FIFO has a reader, so it releases a worker inside a blocking open, and
/// the close ends a read that waits for the FIFO's last writer. The test joins the worker once the
/// worker has answered or ended; a worker that has done neither at the bound stays detached.
#[test]
fn a_marker_is_read_from_a_regular_file_within_its_bound_and_refused_otherwise() {
    let scratch = scratch("marker");
    let record = b"7 (a b) \xff) S 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 99 0 0\n";
    let (file, fifo, link, long) = (
        scratch.join("file"),
        scratch.join("fifo"),
        scratch.join("link"),
        scratch.join("long"),
    );
    fs::write(&file, record.repeat(2)).expect("the marker is written");
    let named = std::ffi::CString::new(fifo.as_os_str().as_bytes()).expect("a path");
    // SAFETY: `mkfifo` reads the NUL-terminated `named`, which outlives the call.
    assert_eq!(unsafe { libc::mkfifo(named.as_ptr(), 0o600) }, 0);
    std::os::unix::fs::symlink(&file, &link).expect("the link is made");
    let bound = usize::try_from(MARKER_BOUND).expect("the bound fits");
    fs::write(&long, vec![b'x'; bound + 1]).expect("the long file is written");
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
    let blocked = refused.recv_timeout(Duration::from_secs(10));
    let timeout = std::sync::mpsc::RecvTimeoutError::Timeout;
    let mut ended = blocked.as_ref().err() != Some(&timeout);
    let begun = Instant::now();
    while !ended && begun.elapsed() < Duration::from_secs(20) {
        let writer = fs::OpenOptions::new()
            .write(true)
            .custom_flags(libc::O_NONBLOCK)
            .open(&fifo);
        let pause = Duration::from_millis(if writer.is_ok() { 100 } else { 1 });
        drop(writer);
        ended = refused.recv_timeout(pause).err() != Some(timeout);
    }
    if ended {
        let _ = worker.join();
    }
    let (read, linked, oversized) = (records(&file), marker(&link), marker(&long));
    fs::remove_dir_all(&scratch).expect("the scratch directory is removed");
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

/// Makes a fresh directory of mode 0700 for a case, under a name no entry of the temporary
/// directory holds, and returns its path.
fn scratch(tag: &str) -> std::path::PathBuf {
    use std::os::unix::fs::DirBuilderExt;
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    loop {
        let at = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("kestrike-tools-{tag}-{}-{at}", std::process::id());
        let path = std::env::temp_dir().join(name);
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("{}: {error}", path.display()),
        }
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
/// refuse each with `EXDEV`. The case skips the namespace legs on a host where `unshare` cannot
/// make a user and a mount namespace.
#[test]
fn a_pidfd_is_owned_only_through_records_beneath_the_held_proc() {
    use std::process::{Command, Stdio};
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
    if std::env::var_os(MOUNTED).is_none() {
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
            .stderr(Stdio::null())
            .status();
        if !probe.is_ok_and(|status| status.success()) {
            return;
        }
        let output = Command::new("unshare")
            .args(unshared)
            .arg(std::env::current_exe().expect("the test executable has a path"))
            .args(["--exact", &id, "--nocapture", "--test-threads=1"])
            .env(MOUNTED, "1")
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
    let scratch = scratch("mounted");
    let root = proc_root().expect("premise: `/proc` is the process file system");
    let device = own_namespace(&root).expect("premise: `/proc` numbers the case");
    let held = opened(pid).expect("premise: a child's pidfd is owned");
    let shown = shows(&root, held.as_raw_fd(), pid, device);
    let number = held.as_raw_fd().to_string();
    let info = format!("/proc/thread-self/fdinfo/{number}");
    let status = "/proc/thread-self/status";
    let mut crossed = Vec::new();
    for (record, name) in [(info.as_str(), "fdinfo"), (status, "status")] {
        let text = fs::read(record).expect("premise: the record reads by its path");
        let copy = scratch.join(name);
        let beneath = if name == "fdinfo" {
            fs::create_dir(&copy).expect("the copy's directory is made");
            fs::write(copy.join(&number), &text).expect("the copy is written");
            bound(&copy, "/proc/thread-self/fdinfo");
            shows(&root, held.as_raw_fd(), pid, device).map(drop)
        } else {
            fs::write(&copy, &text).expect("the copy is written");
            bound(&copy, record);
            opened(pid).map(drop)
        };
        let by_path = marker(Path::new(record)).ok();
        crossed.push((name, by_path == Some(text), beneath));
    }
    drop(child);
    let _ = fs::remove_dir_all(&scratch);
    assert_eq!(shown.ok(), Some(true), "a genuine fdinfo names no pidfd");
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
