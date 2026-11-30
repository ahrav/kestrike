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

/// [`marker`] accepts at most `MARKER_BOUND` bytes and reads up to one extra byte to detect oversized
/// markers.
const MARKER_BOUND: u64 = 64 * 1024;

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
    /// `parsed` reads one record. The command name ends at the last `)`, since a name can hold spaces
    /// and parentheses.
    pub(crate) fn parsed(record: &[u8]) -> Option<Self> {
        let text = std::str::from_utf8(record).ok()?;
        let pid = text.split(' ').next()?.parse().ok()?;
        let fields: Vec<&str> = text[text.rfind(')')? + 1..].split_whitespace().collect();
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
    /// The read fails other than for an absent process, or the record does not parse.
    pub(crate) fn read(pid: libc::pid_t) -> io::Result<Option<Self>> {
        let path = format!("/proc/{pid}/stat");
        match fs::read(&path) {
            Ok(record) => Self::parsed(&record).map(Some).ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidData,
                    format!("{path} holds no stat record"),
                )
            }),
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

/// A process held by a pidfd. Dropping it sends the process SIGKILL through the pidfd.
#[derive(Debug)]
pub(crate) struct Pinned {
    pub(crate) pid: libc::pid_t,
    held: OwnedFd,
}

fn opened(pid: libc::pid_t) -> io::Result<OwnedFd> {
    // SAFETY: `pidfd_open` takes both `pid` and its flags by value.
    let opened = unsafe { libc::syscall(libc::SYS_pidfd_open, pid, 0) };
    if opened < 0 {
        return Err(io::Error::last_os_error());
    }
    let opened = libc::c_int::try_from(opened).expect("a descriptor fits an int");
    // SAFETY: `opened` is a new descriptor that `pidfd_open` returned, and the result alone owns it.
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
            Ok(held) => Self { pid, held },
            Err(error) => panic!("the child {pid} is pinned: {error}"),
        }
    }

    /// `carrying` opens a pidfd for `pid`, reads `/proc/<pid>/environ`, and returns the `Pinned` handle
    /// if an entry equals `name=value` and the pidfd then shows a process that has not exited. A
    /// process that lived across the read kept its id, so the environment read was its own.
    ///
    /// # Errors
    ///
    /// `carrying` propagates pidfd-open and environment-read errors. It returns `InvalidData` if the
    /// environment lacks `name=value` or the process has exited. On refusal, `carrying` drops only the
    /// `OwnedFd`. Only a successful `carrying` call returns a `Pinned` whose destructor sends `SIGKILL`.
    pub(crate) fn carrying(pid: libc::pid_t, name: &str, value: &OsStr) -> io::Result<Self> {
        let held = opened(pid)?;
        let environ = fs::read(format!("/proc/{pid}/environ"))?;
        let token = [name.as_bytes(), b"=", value.as_bytes()].concat();
        let carried = environ.split(|&byte| byte == 0).any(|entry| entry == token);
        if carried && !exited(&held) {
            return Ok(Self { pid, held });
        }
        Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("the process {pid} is no living process that carries {name} of this case"),
        ))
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
                self.held.as_raw_fd(),
                signal,
                std::ptr::null::<libc::siginfo_t>(),
                0,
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
        let _ = self.signal(libc::SIGKILL);
    }
}

/// A blocking read-only open of the FIFO would wait for a writer. The ten-second timeout lets the test
/// fail if the FIFO open blocks.
#[test]
fn a_marker_is_read_from_a_regular_file_within_its_bound_and_refused_otherwise() {
    use std::os::unix::fs::DirBuilderExt;
    static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    let scratch = loop {
        let at = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let name = format!("kestrike-tools-marker-{}-{at}", std::process::id());
        let path = std::env::temp_dir().join(name);
        match fs::DirBuilder::new().mode(0o700).create(&path) {
            Ok(()) => break path,
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
            Err(error) => panic!("{}: {error}", path.display()),
        }
    };
    let record = "7 (a b) c) S 1 7 7 0 -1 0 0 0 0 0 0 0 0 0 20 0 1 0 99 0 0\n";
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
    std::thread::spawn(move || refusal.send(marker(&fifo).map_err(|error| error.to_string())));
    let blocked = refused.recv_timeout(std::time::Duration::from_secs(10));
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
