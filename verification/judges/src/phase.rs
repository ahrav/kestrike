use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd, RawFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::net::UnixStream;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use crate::ledger::READ_LIMIT;
use crate::{Judged, refuse};

/// A phase inherits only these variables from the judge's environment.
pub const PASSED: [&str; 6] = [
    "PATH",
    "HOME",
    "TMPDIR",
    "RUSTUP_HOME",
    "CARGO_HOME",
    "SPDK_PKG_CONFIG_PATH",
];

const POLL: Duration = Duration::from_millis(20);

/// `REAPED` sets the polling deadline after SIGKILL. `Drop` reaps the child when it observes
/// exit.
const REAPED: Duration = Duration::from_secs(10);

const STREAMS: [&str; 2] = ["out", "err"];

/// The working bounds of a lane in whole seconds: each version probe and Git step, the tree
/// copy, the build phase, the run phase, and the grace from SIGTERM to SIGKILL.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bounds {
    pub probe: u64,
    pub copy: u64,
    pub build: u64,
    pub run: u64,
    pub grace: u64,
}

/// A phase's recorded end: the child's exit code, a signal the judge did not send, the code
/// of the judge's own stop (124, 130 or 143), the stream whose capture passed its bound of
/// `READ_LIMIT` bytes, or a spawn that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Exited(i32),
    Signaled(i32),
    Sent(i32),
    Cut(Stream),
    Unstarted,
}

/// One of a phase's two captured streams, `stdout` into `<name>.out` and `stderr` into
/// `<name>.err`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stream {
    Out,
    Err,
}

impl Stream {
    /// The stream's file suffix and its word in a `cut` status line.
    pub fn name(self) -> &'static str {
        match self {
            Stream::Out => "out",
            Stream::Err => "err",
        }
    }

    fn at(index: usize) -> Stream {
        match index {
            0 => Stream::Out,
            _ => Stream::Err,
        }
    }
}

impl Status {
    pub fn line(self) -> String {
        match self {
            Status::Exited(code) => format!("exit {code}\n"),
            Status::Signaled(signal) => format!("signal {signal}\n"),
            Status::Sent(code) => format!("sent {code}\n"),
            Status::Cut(stream) => format!("cut {}\n", stream.name()),
            Status::Unstarted => "unstarted\n".to_owned(),
        }
    }

    pub fn parse(text: &str) -> Option<Status> {
        let line = text.strip_suffix('\n')?;
        let status = match line.split_once(' ') {
            None if line == "unstarted" => Status::Unstarted,
            Some(("exit", number)) => Status::Exited(number.parse().ok()?),
            Some(("signal", number)) => Status::Signaled(number.parse().ok()?),
            Some(("sent", number)) => Status::Sent(number.parse().ok()?),
            Some(("cut", "out")) => Status::Cut(Stream::Out),
            Some(("cut", "err")) => Status::Cut(Stream::Err),
            _ => return None,
        };
        let known = match status {
            Status::Exited(code) => (0..=255).contains(&code),
            Status::Signaled(signal) => (1..=64).contains(&signal),
            Status::Sent(code) => [124, 128 + libc::SIGINT, 128 + libc::SIGTERM].contains(&code),
            Status::Cut(_) | Status::Unstarted => true,
        };
        (known && status.line() == text).then_some(status)
    }
}

#[derive(Default)]
pub struct Clock {
    pub first: Option<(Instant, SystemTime)>,
    pub last: Option<Instant>,
}

pub struct Phase<'a> {
    pub name: &'a str,
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a [(String, String)],
    pub seconds: u64,
}

pub struct Context<'a> {
    pub dir: &'a Path,
    pub grace: u64,
    pub stop: &'a AtomicI32,
}

pub fn file(dir: &Path, name: &str, suffix: &str) -> PathBuf {
    dir.join(format!("{name}.{suffix}"))
}

pub fn create(path: &Path) -> Judged<File> {
    File::create_new(path).map_err(|error| refuse(format!("{}: {error}", path.display())))
}

pub fn write(path: &Path, text: &str) -> Judged<()> {
    written(path, text, File::sync_all)
}

/// `written` writes `text` into a new file `<path>.partial`, syncs it, and renames it to `path`
/// with `RENAME_NOREPLACE`, so `path` appears once its text is written and synced. On an error
/// before the rename, `written` attempts to remove the file it created and reports any cleanup failure.
fn written(path: &Path, text: &str, sync: Flush) -> Judged<()> {
    let mut staged = path.as_os_str().to_owned();
    staged.push(".partial");
    let staged = PathBuf::from(staged);
    let mut file = create(&staged)?;
    let done = file
        .write_all(text.as_bytes())
        .and_then(|()| sync(&file))
        .and_then(|()| renamed(&staged, path));
    done.map_err(|error| {
        let kept = match std::fs::remove_file(&staged) {
            Ok(()) => String::new(),
            Err(removal) => format!(", and removing {} failed: {removal}", staged.display()),
        };
        refuse(format!("{}: {error}{kept}", path.display()))
    })
}

fn renamed(from: &Path, to: &Path) -> io::Result<()> {
    let (from, to) = (cstring(from.as_os_str())?, cstring(to.as_os_str())?);
    // SAFETY: both names are NUL-terminated paths that live through the call.
    let done = unsafe {
        libc::renameat2(
            libc::AT_FDCWD,
            from.as_ptr(),
            libc::AT_FDCWD,
            to.as_ptr(),
            libc::RENAME_NOREPLACE,
        )
    };
    match done {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn cstring(text: &std::ffi::OsStr) -> io::Result<CString> {
    CString::new(text.as_bytes()).map_err(|_| io::Error::from_raw_os_error(libc::EINVAL))
}

fn leaf(name: &str) -> bool {
    !name.is_empty() && name != "." && name != ".." && !name.contains(['/', '\0'])
}

fn waitable() -> Judged<()> {
    // SAFETY: `sigaction` admits an all-zero bit pattern.
    let mut held: libc::sigaction = unsafe { std::mem::zeroed() };
    // SAFETY: a null new action makes `sigaction` only read SIGCHLD's disposition into `held`.
    if unsafe { libc::sigaction(libc::SIGCHLD, std::ptr::null(), &mut held) } != 0 {
        let error = io::Error::last_os_error();
        return Err(refuse(format!("reading SIGCHLD's disposition: {error}")));
    }
    if held.sa_sigaction == libc::SIG_IGN || held.sa_flags & libc::SA_NOCLDWAIT != 0 {
        return Err(refuse(
            "SIGCHLD is ignored or set with SA_NOCLDWAIT, so the kernel would reap the phase's child",
        ));
    }
    Ok(())
}

fn grouped(send: Signaller) -> Judged<()> {
    let pin = pidfd(std::process::id() as libc::pid_t).map_err(|error| {
        refuse(format!(
            "opening a process descriptor of the judge: {error}"
        ))
    })?;
    match send(&pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP) {
        Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(refuse(format!(
            "signalling a process group through a process descriptor, which takes Linux 6.9: \
             {error}"
        ))),
        _ => Ok(()),
    }
}

/// Refuses a soft file-size limit under which a stream file of `READ_LIMIT + 1` bytes would
/// raise SIGXFSZ in the judge.
fn unlimited() -> Judged<()> {
    // SAFETY: an all-zero `rlimit` is a valid value for `getrlimit` to fill.
    let mut limit: libc::rlimit = unsafe { std::mem::zeroed() };
    // SAFETY: `limit` is a live, writable `rlimit`.
    if unsafe { libc::getrlimit(libc::RLIMIT_FSIZE, &mut limit) } != 0 {
        let error = io::Error::last_os_error();
        return Err(refuse(format!(
            "reading the judge's file-size limit: {error}"
        )));
    }
    if limit.rlim_cur != libc::RLIM_INFINITY && limit.rlim_cur <= READ_LIMIT {
        return Err(refuse(format!(
            "the judge's file-size limit of {} bytes is below a stream file's {} bytes",
            limit.rlim_cur,
            READ_LIMIT + 1
        )));
    }
    Ok(())
}

fn pidfd(pid: libc::pid_t) -> io::Result<OwnedFd> {
    // SAFETY: `pidfd_open` takes two integer operands; the call passes six words of C's `long`,
    // the unused ones zero.
    let fd = unsafe {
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
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `pidfd_open` returned a new descriptor, and this `OwnedFd` is its only owner.
    Ok(unsafe { OwnedFd::from_raw_fd(fd as libc::c_int) })
}

/// Sends `signal` through the process descriptor `pin`: with `PIDFD_SIGNAL_PROCESS_GROUP` to the
/// process group the process leads (Linux 6.9), and with no flag to the process alone. `pin`
/// binds the signal target to the original process identity across PID reuse.
fn signalled(pin: &OwnedFd, signal: libc::c_int, flags: libc::c_uint) -> io::Result<()> {
    // SAFETY: `pidfd_send_signal` takes a descriptor, a signal number, a null `siginfo_t` and
    // flags; the call passes six words of C's `long`, the unused ones zero.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            libc::c_long::from(pin.as_raw_fd()),
            libc::c_long::from(signal),
            std::ptr::null::<libc::siginfo_t>() as libc::c_long,
            libc::c_long::from(flags),
            0 as libc::c_long,
            0 as libc::c_long,
        )
    };
    match sent {
        0 => Ok(()),
        _ => Err(io::Error::last_os_error()),
    }
}

fn decode(code: libc::c_int, value: libc::c_int) -> io::Result<Option<Status>> {
    match code {
        libc::CLD_EXITED => Ok(Some(Status::Exited(value))),
        libc::CLD_KILLED | libc::CLD_DUMPED => Ok(Some(Status::Signaled(value))),
        libc::CLD_TRAPPED | libc::CLD_STOPPED | libc::CLD_CONTINUED => Ok(None),
        code => Err(io::Error::other(format!(
            "a child event of unknown code {code}"
        ))),
    }
}

/// With `WNOHANG`, `waited` returns `Ok(None)` when `waitid` reports no event, and `WNOWAIT`
/// leaves an exited child waitable.
fn waited(pin: &OwnedFd, flags: libc::c_int) -> io::Result<Option<Status>> {
    loop {
        // SAFETY: an all-zero `siginfo_t` is a valid value for `waitid` to fill.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let id = pin.as_raw_fd() as libc::id_t;
        // SAFETY: `info` is a live, writable `siginfo_t`.
        if unsafe { libc::waitid(libc::P_PIDFD, id, &mut info, flags) } != 0 {
            let error = io::Error::last_os_error();
            if error.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            return Err(error);
        }
        // SAFETY: `waitid` returned 0, so `info` holds a child's state or a zero `si_pid`.
        if unsafe { info.si_pid() } == 0 {
            return Ok(None);
        }
        // SAFETY: `si_pid` is set, so `si_status` holds the child's exit code or signal.
        return decode(info.si_code, unsafe { info.si_status() });
    }
}

const UNREAPED: libc::c_int = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;

struct Owned {
    pid: libc::pid_t,
    pin: Option<OwnedFd>,
    send: Signaller,
    /// The sender keeps the thread that forked the child alive until the sender drops; the
    /// kernel sends the child its parent-death signal when that thread ends.
    alive: Option<mpsc::Sender<()>>,
}

impl Owned {
    /// `pinned` opens a process descriptor on `pid` and verifies through it that `pid` names an
    /// unreaped child of this process.
    fn pinned(pid: libc::pid_t, send: Signaller) -> io::Result<Owned> {
        let pin = pidfd(pid)?;
        waited(&pin, UNREAPED)?;
        Ok(Owned {
            pid,
            pin: Some(pin),
            send,
            alive: None,
        })
    }

    fn grouped(&self) -> Judged<()> {
        let (pid, Some(pin)) = (self.pid, &self.pin) else {
            return Ok(());
        };
        match (self.send)(pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(refuse(format!(
                "signalling the group of process {pid} through its descriptor, which takes \
                 Linux 6.9: {error}"
            ))),
            _ => Ok(()),
        }
    }

    /// `forget` releases the descriptor and the forking thread's sender once another waiter has
    /// reaped the child.
    fn forget(&mut self) {
        self.pin = None;
        self.alive = None;
    }

    /// `signal` targets the child's process group and returns `Ok(())` when the group is empty
    /// (`ESRCH`).
    fn signal(&self, signal: libc::c_int) -> Judged<()> {
        self.sent(signal, libc::PIDFD_SIGNAL_PROCESS_GROUP)
    }

    /// `killed` sends SIGKILL to the child and to its process group, while the unreaped child's PID
    /// still names both.
    fn killed(&self) -> Judged<()> {
        self.sent(libc::SIGKILL, 0)?;
        self.sent(libc::SIGKILL, libc::PIDFD_SIGNAL_PROCESS_GROUP)
    }

    fn sent(&self, signal: libc::c_int, flags: libc::c_uint) -> Judged<()> {
        let Some(pin) = &self.pin else {
            return Ok(());
        };
        match (self.send)(pin, signal, flags) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(refuse(format!(
                "sending signal {signal} to process {} or its group: {error}",
                self.pid
            ))),
            _ => Ok(()),
        }
    }

    fn kill(&self) {
        if let Some(pin) = &self.pin {
            let _ = signalled(pin, libc::SIGKILL, 0);
            let _ = signalled(pin, libc::SIGKILL, libc::PIDFD_SIGNAL_PROCESS_GROUP);
        }
    }

    fn observe(&mut self) -> Judged<Option<Status>> {
        let (pid, Some(pin)) = (self.pid, &self.pin) else {
            return Ok(None);
        };
        match waited(pin, UNREAPED) {
            Ok(end) => Ok(end),
            Err(error) => {
                self.kill();
                if error.raw_os_error() == Some(libc::ECHILD) {
                    self.pin = None;
                    return Err(refuse(format!(
                        "waiting for process {pid}: another waiter reaped it"
                    )));
                }
                Err(refuse(format!("waiting for process {pid}: {error}")))
            }
        }
    }

    fn reap(&mut self) -> Judged<()> {
        let pid = self.pid;
        let Some(pin) = &self.pin else {
            return Ok(());
        };
        loop {
            match waited(pin, libc::WEXITED) {
                Ok(None) => {}
                Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
                    self.pin = None;
                    return Err(refuse(format!(
                        "reaping process {pid}: another waiter reaped it"
                    )));
                }
                Err(error) => return Err(refuse(format!("reaping process {pid}: {error}"))),
                Ok(Some(_)) => {
                    self.pin = None;
                    return Ok(());
                }
            }
        }
    }

    fn hand_off(&mut self) {
        let alive = self.alive.take();
        if let Some(pin) = self.pin.take() {
            let _ = thread::Builder::new().spawn(move || {
                masked();
                while let Ok(None) = waited(&pin, libc::WEXITED) {}
                drop(alive);
            });
        }
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.pin.is_none() {
            return;
        }
        self.kill();
        let until = Instant::now() + REAPED;
        loop {
            match self.observe() {
                Ok(Some(_)) => {
                    let _ = self.reap();
                    return;
                }
                Ok(None) if Instant::now() < until => thread::sleep(POLL),
                _ => break,
            }
        }
        self.hand_off();
    }
}

enum Event {
    Ended(usize, io::Result<()>),
    Cut(usize),
    Synced(usize, io::Result<()>),
    Noted(io::Result<()>),
}

type Flush = fn(&File) -> io::Result<()>;

type Signaller = fn(&OwnedFd, libc::c_int, libc::c_uint) -> io::Result<()>;

#[derive(Clone, Copy)]
struct Seams {
    stream: Flush,
    record: Flush,
    start: fn(usize) -> io::Result<()>,
    opened: fn(),
    signal: Signaller,
    held: fn(),
    noting: fn(),
}

fn started(_: usize) -> io::Result<()> {
    Ok(())
}

fn opened() {}

const SEAMS: Seams = Seams {
    stream: File::sync_all,
    record: File::sync_all,
    start: started,
    opened,
    signal: signalled,
    held: opened,
    noting: opened,
};

fn masked() {
    // SAFETY: an all-zero `sigset_t` is a valid value for `sigfillset` to fill.
    let mut set: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: `set` remains live and writable throughout the unsafe block.
    unsafe {
        libc::sigfillset(&mut set);
        for kept in [
            libc::SIGSEGV,
            libc::SIGBUS,
            libc::SIGFPE,
            libc::SIGILL,
            libc::SIGTRAP,
            libc::SIGSYS,
            libc::SIGABRT,
        ] {
            libc::sigdelset(&mut set, kept);
        }
        libc::pthread_sigmask(libc::SIG_BLOCK, &set, std::ptr::null_mut());
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Copied {
    Ended,
    Cancelled,
    Faulted,
}

fn readable(from: &File) -> io::Result<bool> {
    let mut polled = libc::pollfd {
        fd: from.as_raw_fd(),
        events: libc::POLLIN,
        revents: 0,
    };
    let slice = libc::c_int::try_from(POLL.as_millis()).unwrap_or(libc::c_int::MAX);
    // SAFETY: `polled` is one live, writable `pollfd`.
    match unsafe { libc::poll(&mut polled, 1, slice) } {
        0 => Ok(false),
        -1 => {
            let error = io::Error::last_os_error();
            match error.kind() {
                io::ErrorKind::Interrupted => Ok(false),
                _ => Err(error),
            }
        }
        _ => Ok(true),
    }
}

fn capture(
    index: usize,
    mut from: &File,
    mut to: &File,
    limit: u64,
    cancel: &AtomicBool,
    done: &mpsc::Sender<Event>,
) -> Copied {
    let mut buffer = vec![0u8; 1 << 16];
    let (mut kept, mut keeping, mut faulted) = (0u64, true, false);
    let fault = |faulted: bool, error| {
        if !faulted {
            let _ = done.send(Event::Ended(index, Err(error)));
        }
        Copied::Faulted
    };
    loop {
        if cancel.load(Ordering::SeqCst) {
            return if faulted {
                Copied::Faulted
            } else {
                Copied::Cancelled
            };
        }
        match readable(from) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(error) => return fault(faulted, error),
        }
        let count = match from.read(&mut buffer) {
            Ok(0) if faulted => return Copied::Faulted,
            Ok(0) => return Copied::Ended,
            Ok(count) => count,
            Err(error)
                if matches!(
                    error.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::Interrupted
                ) =>
            {
                continue;
            }
            Err(error) => return fault(faulted, error),
        };
        if !keeping {
            continue;
        }
        let room = limit.saturating_add(1).saturating_sub(kept);
        let room = usize::try_from(room).map_or(count, |room| room.min(count));
        match to.write_all(&buffer[..room]) {
            Ok(()) => {
                kept = kept.saturating_add(room as u64);
                if kept > limit {
                    keeping = false;
                    let _ = done.send(Event::Cut(index));
                }
            }
            Err(error) => {
                (keeping, faulted) = (false, true);
                let _ = done.send(Event::Ended(index, Err(error)));
            }
        }
    }
}

fn nonblocking(file: &File) -> io::Result<()> {
    let fd = file.as_raw_fd();
    // SAFETY: `fcntl` with `F_GETFL` takes a descriptor alone and reads its status flags.
    let flags = unsafe { libc::fcntl(fd, libc::F_GETFL) };
    // SAFETY: `fcntl` with `F_SETFL` takes a descriptor and an integer of status flags.
    if flags < 0 || unsafe { libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK) } != 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

fn copier(
    index: usize,
    from: impl Into<OwnedFd>,
    to: File,
    seams: Seams,
    done: mpsc::Sender<Event>,
    cancel: Arc<AtomicBool>,
) -> io::Result<thread::JoinHandle<()>> {
    (seams.start)(index)?;
    let from = File::from(from.into());
    nonblocking(&from)?;
    thread::Builder::new().spawn(move || {
        masked();
        let copied = capture(index, &from, &to, READ_LIMIT, &cancel, &done);
        if copied == Copied::Ended {
            let _ = done.send(Event::Ended(index, Ok(())));
        }
        if copied != Copied::Faulted {
            let _ = done.send(Event::Synced(index, (seams.stream)(&to)));
        }
    })
}

struct Cancel(Arc<AtomicBool>);

impl Cancel {
    fn set(&self) {
        self.0.store(true, Ordering::SeqCst);
    }
}

impl Drop for Cancel {
    fn drop(&mut self) {
        self.set();
    }
}

fn noter(
    pid: libc::pid_t,
    mut to: File,
    seams: Seams,
    done: mpsc::Sender<Event>,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().spawn(move || {
        masked();
        (seams.noting)();
        let noted = to
            .write_all(format!("{pid}\n").as_bytes())
            .and_then(|()| (seams.record)(&to));
        let _ = done.send(Event::Noted(noted));
    })
}

fn environment(phase: &Phase) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = PASSED
        .iter()
        .filter_map(|key| std::env::var_os(key).map(|value| (OsString::from(key), value)))
        .collect();
    for (key, value) in phase.env {
        env.retain(|(held, _)| held != key.as_str());
        env.push((key.into(), value.into()));
    }
    env
}

fn candidates(program: &str, env: &[(OsString, OsString)], cwd: &Path) -> Vec<CString> {
    if program.is_empty() {
        return Vec::new();
    }
    if program.contains('/') {
        return cstring(program.as_ref()).into_iter().collect();
    }
    let path = env.iter().find(|(key, _)| key == "PATH").map_or_else(
        || OsString::from("/bin:/usr/bin"),
        |(_, value)| value.clone(),
    );
    let base = std::env::current_dir().unwrap_or_default().join(cwd);
    std::env::split_paths(&path)
        .filter_map(|dir| cstring(base.join(dir).join(program).as_os_str()).ok())
        .collect()
}

/// The errors after which `execvp` goes on to the next path of `PATH`.
const NEXT: [libc::c_int; 6] = [
    libc::ENOENT,
    libc::ENOTDIR,
    libc::EACCES,
    libc::ESTALE,
    libc::ENODEV,
    libc::ETIMEDOUT,
];

/// The child writes its process ID into `told`, which the parent reads through `report`
/// without blocking, and then reads one byte from `held` before it starts the program: the end
/// of `release` ahead of that byte ends the child unstarted. Every end is close-on-exec.
struct Gate {
    report: File,
    told: OwnedFd,
    release: UnixStream,
    held: UnixStream,
}

impl Gate {
    fn new() -> io::Result<Gate> {
        let mut ends = [0; 2];
        // SAFETY: `pipe2` writes two descriptors into `ends`, which lives through the call.
        if unsafe { libc::pipe2(ends.as_mut_ptr(), libc::O_CLOEXEC | libc::O_NONBLOCK) } != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: `pipe2` returned two open descriptors that nothing else owns.
        let (report, told) = unsafe { (File::from_raw_fd(ends[0]), OwnedFd::from_raw_fd(ends[1])) };
        let (release, held) = UnixStream::pair()?;
        Ok(Gate {
            report,
            told,
            release,
            held,
        })
    }
}

/// The parent's ends of a [`Gate`].
struct Ends {
    report: File,
    release: UnixStream,
}

fn command(
    program: &str,
    args: &[String],
    phase: &Phase,
    gate: Gate,
    seams: Seams,
) -> (Command, Ends) {
    let env = environment(phase);
    let mut command = Command::new(program);
    command
        .args(args)
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let paths = candidates(program, &env, phase.cwd);
    let cwd = cstring(phase.cwd.as_os_str()).ok();
    let words = |text: OsString| CString::new(text.into_vec()).unwrap_or_default();
    let argv: Vec<CString> = std::iter::once(OsString::from(program))
        .chain(args.iter().map(OsString::from))
        .map(words)
        .collect();
    let envp: Vec<CString> = env
        .into_iter()
        .map(|(mut key, value)| {
            key.push("=");
            key.push(value);
            words(key)
        })
        .collect();
    let mut pointers: Vec<usize> = argv.iter().map(|word| word.as_ptr() as usize).collect();
    pointers.push(0);
    let split = pointers.len();
    pointers.extend(envp.iter().map(|word| word.as_ptr() as usize));
    pointers.push(0);
    let parent = std::process::id() as libc::pid_t;
    let (killed, zero) = (libc::SIGKILL as libc::c_ulong, 0 as libc::c_ulong);
    // SAFETY: an all-zero `sigset_t` is a valid value for `pthread_sigmask` to fill.
    let mut mask: libc::sigset_t = unsafe { std::mem::zeroed() };
    // SAFETY: a null new set makes `pthread_sigmask` only read the calling thread's mask.
    unsafe { libc::pthread_sigmask(libc::SIG_BLOCK, std::ptr::null(), &mut mask) };
    let Gate {
        report,
        told,
        release,
        held,
    } = gate;
    let theirs: RawFd = release.as_raw_fd();
    // SAFETY: `pre_exec` runs the hook in the forked child, which holds one thread. The hook
    // makes async-signal-safe calls alone, on values built ahead of the fork; it allocates
    // nothing and its errors hold a raw code alone.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, killed, zero, zero, zero) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            let id = libc::getpid().to_ne_bytes();
            let wrote = libc::write(told.as_raw_fd(), id.as_ptr().cast(), id.len());
            if usize::try_from(wrote) != Ok(id.len()) {
                return Err(io::Error::from_raw_os_error(libc::EIO));
            }
            if libc::close(theirs) != 0 {
                return Err(io::Error::last_os_error());
            }
            let marked = libc::syscall(
                libc::SYS_close_range,
                3 as libc::c_long,
                libc::c_uint::MAX as libc::c_long,
                libc::CLOSE_RANGE_CLOEXEC as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
                0 as libc::c_long,
            );
            if marked != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::signal(libc::SIGXFSZ, libc::SIG_DFL) == libc::SIG_ERR {
                return Err(io::Error::last_os_error());
            }
            let Some(cwd) = &cwd else {
                return Err(io::Error::from_raw_os_error(libc::EINVAL));
            };
            if libc::chdir(cwd.as_ptr()) != 0 {
                return Err(io::Error::last_os_error());
            }
            (seams.held)();
            let mut byte = [0u8; 1];
            loop {
                match libc::read(held.as_raw_fd(), byte.as_mut_ptr().cast(), 1) {
                    1 => break,
                    0 => return Err(io::Error::from_raw_os_error(libc::ECANCELED)),
                    _ => {
                        let error = io::Error::last_os_error();
                        if error.raw_os_error() != Some(libc::EINTR) {
                            return Err(error);
                        }
                    }
                }
            }
            if libc::pthread_sigmask(libc::SIG_SETMASK, &mask, std::ptr::null_mut()) != 0 {
                return Err(io::Error::from_raw_os_error(libc::EINVAL));
            }
            let _ = (&argv, &envp);
            let (mut denied, mut last) = (false, libc::ENOENT);
            for path in &paths {
                libc::execve(
                    path.as_ptr(),
                    pointers.as_ptr().cast::<*const libc::c_char>(),
                    pointers[split..].as_ptr().cast::<*const libc::c_char>(),
                );
                let error = io::Error::last_os_error();
                match error.raw_os_error() {
                    Some(libc::EACCES) => denied = true,
                    Some(errno) if NEXT.contains(&errno) => last = errno,
                    _ => return Err(error),
                }
            }
            Err(io::Error::from_raw_os_error(if denied {
                libc::EACCES
            } else {
                last
            }))
        });
    }
    (command, Ends { report, release })
}

/// Runs one phase under the sole-waiter invariant: the phase's child stays unreaped until this
/// runner's own wait. The unreaped leader reserves both IDs: its PID identifies the child when
/// `run` opens the pidfd, and its process group ID identifies the group when `run` signals it.
/// The caller keeps the invariant by reaping its children by their own ids alone; `run`
/// refuses, before any spawn, a SIGCHLD that is ignored or carries `SA_NOCLDWAIT`.
pub fn run(phase: &Phase, context: &Context, clock: &mut Clock) -> Judged<Status> {
    run_with(phase, context, clock, SEAMS)
}

fn run_with(phase: &Phase, context: &Context, clock: &mut Clock, seams: Seams) -> Judged<Status> {
    let (dir, name) = (context.dir, phase.name);
    if !leaf(name) {
        return Err(refuse(format!(
            "the phase name {name:?} is not one path component"
        )));
    }
    let Some((program, args)) = phase.argv.split_first() else {
        return Err(refuse(format!("the {name} phase has no program")));
    };
    let (seconds, grace) = (phase.seconds, context.grace);
    let range = || {
        refuse(format!(
            "the {name} phase's deadline of {seconds} seconds with a grace of {grace} seconds \
             is out of range"
        ))
    };
    let span = Duration::from_secs(grace)
        .checked_mul(2)
        .and_then(|graces| graces.checked_add(Duration::from_secs(seconds)));
    if span
        .and_then(|span| Instant::now().checked_add(span))
        .is_none()
    {
        return Err(range());
    }
    waitable()?;
    for suffix in ["out", "err", "pgid", "status", "status.partial"] {
        let taken = file(dir, name, suffix);
        match std::fs::symlink_metadata(&taken) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Ok(_) => return Err(refuse(format!("{} already exists", taken.display()))),
            Err(error) => return Err(refuse(format!("{}: {error}", taken.display()))),
        }
    }
    let status = file(dir, name, "status");
    let stop = |status: &Path| -> Judged<Option<Status>> {
        let Some(stop) = stopped(context.stop) else {
            return Ok(None);
        };
        let sent = Status::Sent(stop.map_err(refuse)?);
        written(status, &sent.line(), seams.record)?;
        Ok(Some(sent))
    };
    unlimited()?;
    if let Some(sent) = stop(&status)? {
        return Ok(sent);
    }
    grouped(seams.signal)?;
    let out = create(&file(dir, name, "out"))?;
    let mut err = create(&file(dir, name, "err"))?;
    let pgid = create(&file(dir, name, "pgid"))?;
    (seams.opened)();
    let gate = Gate::new().map_err(|error| {
        refuse(format!(
            "opening the {name} phase's launch channels: {error}"
        ))
    })?;
    let (command, ends) = command(program, args, phase, gate, seams);
    if let Some(sent) = stop(&status)? {
        return Ok(sent);
    }
    let spawned = Instant::now();
    let deadline = spawned
        .checked_add(Duration::from_secs(seconds))
        .ok_or_else(range)?;
    clock.first.get_or_insert((spawned, SystemTime::now()));
    let (done, events) = mpsc::channel();
    let run = Run {
        phase,
        context,
        seams,
        deadline,
        done,
        events,
    };
    let mut streams = Streams::default();
    let ended = match launched(&run, command, ends, pgid, &mut streams) {
        Ok(Launch::Started(child, owned)) => supervise(&run, child, owned, [out, err], streams),
        Ok(Launch::Failed(error)) => {
            let noted = writeln!(err, "{program}: {error}").and_then(|()| (seams.record)(&err));
            let shown = file(dir, name, "err");
            noted
                .map_err(|error| refuse(format!("{}: {error}", shown.display())))
                .and_then(|()| recorded(&run.events, &mut streams, grace, name))
                .and_then(|()| stop(&status))
                .and_then(|sent| match sent {
                    Some(sent) => Ok(sent),
                    None => written(&status, &Status::Unstarted.line(), seams.record)
                        .map(|()| Status::Unstarted),
                })
        }
        Ok(Launch::Cut(Ok(code))) => recorded(&run.events, &mut streams, grace, name)
            .and_then(|()| written(&status, &Status::Sent(code).line(), seams.record))
            .map(|()| Status::Sent(code)),
        Ok(Launch::Cut(Err(fault))) => Err(refuse(fault)),
        Err(verdict) => Err(verdict),
    };
    clock.last = Some(Instant::now());
    ended
}

struct Run<'a> {
    phase: &'a Phase<'a>,
    context: &'a Context<'a>,
    seams: Seams,
    deadline: Instant,
    done: mpsc::Sender<Event>,
    events: mpsc::Receiver<Event>,
}

enum Launch {
    Started(Child, Owned),
    Failed(io::Error),
    Cut(Result<i32, String>),
}

fn reported(mut report: &File) -> Option<libc::pid_t> {
    let mut id = [0; size_of::<libc::pid_t>()];
    match report.read(&mut id) {
        Ok(count) if count == id.len() => Some(libc::pid_t::from_ne_bytes(id)),
        _ => None,
    }
}

fn adopted(
    run: &Run,
    pid: libc::pid_t,
    pgid: &mut Option<File>,
    streams: &mut Streams,
) -> (Option<Owned>, Option<String>) {
    let owned = match Owned::pinned(pid, run.seams.signal) {
        Ok(owned) => owned,
        Err(error) if matches!(error.raw_os_error(), Some(libc::ESRCH | libc::ECHILD)) => {
            return (None, None);
        }
        Err(error) => {
            let fault = format!("opening a process descriptor of process {pid}: {error}");
            return (None, Some(fault));
        }
    };
    if let Err(verdict) = owned.grouped() {
        return (Some(owned), Some(verdict.detail));
    }
    if let Some(to) = pgid.take() {
        match noter(pid, to, run.seams, run.done.clone()) {
            Ok(_) => streams.noting = true,
            Err(error) => {
                let name = run.phase.name;
                let fault = format!("starting the record of the group id of {name}: {error}");
                return (Some(owned), Some(fault));
            }
        }
    }
    (Some(owned), None)
}

fn launched(
    run: &Run,
    command: Command,
    ends: Ends,
    pgid: File,
    streams: &mut Streams,
) -> Judged<Launch> {
    let name = run.phase.name;
    let Ends { report, release } = ends;
    let (handed, taken) = mpsc::channel();
    let (alive, ended) = mpsc::channel::<()>();
    let mut command = command;
    thread::Builder::new()
        .spawn(move || {
            masked();
            let started = command.spawn();
            drop(command);
            match handed.send(started) {
                Ok(()) => {
                    let _ = ended.recv();
                }
                Err(mpsc::SendError(Ok(mut child))) => {
                    let _ = child.kill();
                    let _ = child.wait();
                }
                Err(_) => {}
            }
        })
        .map_err(|error| refuse(format!("starting the launch of the {name} phase: {error}")))?;
    let (mut owned, mut pgid, mut release) = (None, Some(pgid), Some(release));
    let (mut cut, mut started) = (None, None);
    while cut.is_none() {
        if owned.is_none()
            && let Some(pid) = reported(&report)
        {
            let (pinned, fault) = adopted(run, pid, &mut pgid, streams);
            (owned, cut) = (pinned, fault.map(Err));
        }
        streams.take(&run.events, name);
        cut = cut.or_else(|| streams.fault.take().map(Err));
        if cut.is_none()
            && matches!(streams.noted, Some(Ok(())))
            && let Some(mut end) = release.take()
            && let Err(error) = end.write_all(b"1")
        {
            cut = Some(Err(format!(
                "releasing the {name} phase's program: {error}"
            )));
        }
        if cut.is_none() {
            match taken.try_recv() {
                Ok(Ok(child)) => {
                    let pid = child.id() as libc::pid_t;
                    if owned.is_none() {
                        let (pinned, fault) = adopted(run, pid, &mut pgid, streams);
                        (owned, cut) = (pinned, fault.map(Err));
                    }
                    match owned.take() {
                        Some(mut held) if cut.is_none() && held.pid == pid => {
                            held.alive = Some(alive);
                            return Ok(Launch::Started(child, held));
                        }
                        held => {
                            owned = held;
                            cut = cut.or(Some(Err(format!(
                                "the {name} phase's program {pid} started with no pinned descriptor"
                            ))));
                            started = Some(Ok(child));
                        }
                    }
                }
                Ok(Err(error)) => {
                    if let Some(held) = &mut owned {
                        held.forget();
                    }
                    return Ok(Launch::Failed(error));
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    cut = Some(Err(format!(
                        "the thread that starts the {name} phase ended with no answer"
                    )));
                }
            }
        }
        if cut.is_none() {
            let due = (Instant::now() >= run.deadline).then_some(Ok(124));
            cut = stopped(run.context.stop).or(due);
        }
        if cut.is_none() {
            thread::sleep(POLL);
        }
    }
    drop(release);
    halted(run, owned, started, taken, &report, alive);
    Ok(Launch::Cut(cut.unwrap_or(Ok(124))))
}

fn halted(
    run: &Run,
    mut owned: Option<Owned>,
    mut started: Option<io::Result<Child>>,
    taken: mpsc::Receiver<io::Result<Child>>,
    report: &File,
    alive: mpsc::Sender<()>,
) {
    let (until, mut killed) = (Instant::now() + REAPED, false);
    loop {
        if owned.is_none() {
            owned = reported(report).and_then(|pid| Owned::pinned(pid, run.seams.signal).ok());
        }
        if let Some(held) = owned.as_ref().filter(|_| !killed) {
            held.kill();
            killed = true;
        }
        if started.is_some() {
            break;
        }
        match taken.try_recv() {
            Ok(result) => started = Some(result),
            Err(mpsc::TryRecvError::Empty) if Instant::now() < until => thread::sleep(POLL),
            Err(_) => break,
        }
    }
    match (started, owned) {
        (Some(Ok(child)), Some(mut held)) if held.pid == child.id() as libc::pid_t => {
            held.alive = Some(alive);
            drop(child);
            drop(held);
        }
        (Some(Ok(mut child)), held) => {
            if let Some(mut held) = held {
                held.forget();
            }
            let _ = child.kill();
            let _ = thread::Builder::new().spawn(move || {
                masked();
                let _ = child.wait();
                drop(alive);
            });
        }
        (_, Some(mut held)) => held.forget(),
        (_, None) => {}
    }
}

fn recorded(
    events: &mpsc::Receiver<Event>,
    streams: &mut Streams,
    grace: u64,
    name: &str,
) -> Judged<()> {
    let (bound, began) = (Duration::from_secs(grace.max(1)), Instant::now());
    while streams.noting && streams.noted.is_none() {
        match events.recv_timeout(bound.saturating_sub(began.elapsed())) {
            Ok(Event::Noted(noted)) => streams.noted = Some(noted),
            Ok(_) => {}
            Err(_) => {
                return Err(refuse(format!(
                    "the {name} phase's records did not sync within {grace} seconds"
                )));
            }
        }
    }
    match &streams.noted {
        Some(Err(error)) => Err(refuse(format!("recording the group id of {name}: {error}"))),
        _ => Ok(()),
    }
}

fn supervise(
    run: &Run,
    mut child: Child,
    mut owned: Owned,
    files: [File; 2],
    mut launch: Streams,
) -> Judged<Status> {
    let (dir, name) = (run.context.dir, run.phase.name);
    let piped = (child.stdout.take(), child.stderr.take());
    drop(child);
    let (Some(stdout), Some(stderr)) = piped else {
        return Err(refuse(format!("the {name} phase's streams are not piped")));
    };
    let [out, err] = files;
    let cancel = Cancel(Arc::new(AtomicBool::new(false)));
    let copy = |error| {
        refuse(format!(
            "starting a stream copy of the {name} phase: {error}"
        ))
    };
    let flag = || Arc::clone(&cancel.0);
    let first = copier(0, stdout, out, run.seams, run.done.clone(), flag()).map_err(copy)?;
    let second = copier(1, stderr, err, run.seams, run.done.clone(), flag()).map_err(copy)?;
    let readers = [first, second];
    let (status, mut streams) = watch(
        &mut owned,
        run.deadline,
        run.context,
        name,
        &run.events,
        &readers,
    )?;
    cancel.set();
    streams.noting = launch.noting;
    if streams.noted.is_none() {
        streams.noted = launch.noted.take();
    }
    settled(&run.events, streams, &readers, run.context.grace, name)?;
    written(&file(dir, name, "status"), &status.line(), run.seams.record)?;
    Ok(status)
}

fn stopped(stop: &AtomicI32) -> Option<Result<i32, String>> {
    match stop.load(Ordering::SeqCst) {
        0 => None,
        signal @ (libc::SIGINT | libc::SIGTERM) => Some(Ok(128 + signal)),
        signal => Some(Err(format!(
            "the judge's stop flag holds signal {signal}, neither SIGINT nor SIGTERM"
        ))),
    }
}

#[derive(Default)]
struct Streams {
    ended: [bool; 2],
    faulted: [bool; 2],
    synced: [Option<io::Result<()>>; 2],
    cut: Option<usize>,
    noting: bool,
    noted: Option<io::Result<()>>,
    fault: Option<String>,
}

impl Streams {
    fn take(&mut self, events: &mpsc::Receiver<Event>, name: &str) {
        for event in events.try_iter() {
            match event {
                Event::Ended(index, Ok(())) => self.ended[index] = true,
                Event::Cut(index) => {
                    self.cut.get_or_insert(index);
                }
                Event::Ended(index, Err(error)) => {
                    self.faulted[index] = true;
                    let stream = STREAMS[index];
                    self.fault
                        .get_or_insert(format!("the stream {name}.{stream}: {error}"));
                }
                Event::Synced(index, Err(error)) => {
                    let stream = STREAMS[index];
                    self.fault
                        .get_or_insert(format!("syncing {name}.{stream}: {error}"));
                    self.synced[index] = Some(Err(error));
                }
                Event::Synced(index, Ok(())) => self.synced[index] = Some(Ok(())),
                Event::Noted(Err(error)) => {
                    self.fault
                        .get_or_insert(format!("recording the group id of {name}: {error}"));
                    self.noted = Some(Err(error));
                }
                Event::Noted(Ok(())) => self.noted = Some(Ok(())),
            }
        }
    }

    fn check(
        &mut self,
        events: &mpsc::Receiver<Event>,
        readers: &[thread::JoinHandle<()>; 2],
        name: &str,
    ) {
        self.take(events, name);
        for (index, reader) in readers.iter().enumerate() {
            let silent = !self.ended[index] && !self.faulted[index];
            if silent && reader.is_finished() {
                self.take(events, name);
                if !self.ended[index] && !self.faulted[index] {
                    self.faulted[index] = true;
                    let stream = STREAMS[index];
                    self.fault
                        .get_or_insert(format!("the copy of {name}.{stream} panicked"));
                }
            }
        }
    }

    fn done(&self, readers: &[thread::JoinHandle<()>; 2]) -> bool {
        (0..2)
            .all(|index| self.ended[index] || (self.faulted[index] && readers[index].is_finished()))
    }
}

fn watch(
    owned: &mut Owned,
    deadline: Instant,
    context: &Context,
    name: &str,
    events: &mpsc::Receiver<Event>,
    readers: &[thread::JoinHandle<()>; 2],
) -> Judged<(Status, Streams)> {
    let pid = owned.pid;
    let grace = Duration::from_secs(context.grace);
    let mut observed = None;
    let mut streams = Streams::default();
    let mut sent: Option<(Result<Status, String>, Instant)> = None;
    let mut killed: Option<Instant> = None;
    loop {
        let seen = owned.observe()?;
        if observed.is_none() {
            observed = seen;
        }
        streams.check(events, readers, name);
        let done = observed.is_some() && streams.done(readers);
        let now = Instant::now();
        if sent.is_none() {
            let due = (now >= deadline).then_some(Ok(Status::Sent(124)));
            let cut = streams.cut.map(|index| Ok(Status::Cut(Stream::at(index))));
            let reason = streams
                .fault
                .take()
                .map(Err)
                .or_else(|| stopped(context.stop).map(|stop| stop.map(Status::Sent)))
                .or(due)
                .or(cut);
            match reason {
                Some(reason) => {
                    if !done {
                        owned.signal(libc::SIGTERM)?;
                    }
                    sent = Some((reason, now));
                }
                None if done => break,
                None => {}
            }
        }
        if let Some((_, at)) = &sent {
            if done {
                break;
            }
            match killed {
                None if now.duration_since(*at) >= grace => {
                    owned.killed()?;
                    killed = Some(now);
                }
                Some(at) if now.duration_since(at) >= grace => break,
                _ => {}
            }
        }
        thread::sleep(POLL);
    }
    owned.killed()?;
    if observed.is_none() {
        observed = owned.observe()?;
    }
    streams.check(events, readers, name);
    match observed {
        Some(_) => owned.reap()?,
        None => owned.hand_off(),
    }
    let sent = sent.map(|(reason, _)| reason);
    let status = concluded(sent, observed, streams.fault.take(), pid)?;
    Ok((status, streams))
}

/// A fault after the judge's own stop refuses the phase. A judge-issued stop code or a capture
/// cut takes precedence over the child's observed status. When `sent` and `fault` are both
/// `None`, `concluded` returns the observed child status if present and refuses the phase
/// otherwise.
fn concluded(
    sent: Option<Result<Status, String>>,
    end: Option<Status>,
    fault: Option<String>,
    pid: libc::pid_t,
) -> Judged<Status> {
    if let Some(Err(first)) = sent {
        return Err(refuse(first));
    }
    if let Some(fault) = fault {
        return Err(refuse(fault));
    }
    match (sent, end) {
        (Some(Err(fault)), _) => Err(refuse(fault)),
        (Some(Ok(stop)), _) => Ok(stop),
        (None, Some(end)) => Ok(end),
        (None, None) => Err(refuse(format!("process {pid} outlived its SIGKILL"))),
    }
}

fn settled(
    events: &mpsc::Receiver<Event>,
    mut streams: Streams,
    readers: &[thread::JoinHandle<()>; 2],
    grace: u64,
    name: &str,
) -> Judged<()> {
    let (bound, began) = (Duration::from_secs(grace.max(1)), Instant::now());
    loop {
        streams.take(events, name);
        let finished = readers.iter().all(thread::JoinHandle::is_finished);
        if finished && (!streams.noting || streams.noted.is_some()) {
            break;
        }
        if began.elapsed() >= bound {
            return Err(refuse(format!(
                "the {name} phase's records did not sync within {grace} seconds"
            )));
        }
        thread::sleep(POLL);
    }
    streams.take(events, name);
    if let Some(fault) = streams.fault.take() {
        return Err(refuse(fault));
    }
    for (stream, synced) in STREAMS.iter().zip(&streams.synced) {
        if !matches!(synced, Some(Ok(()))) {
            return Err(refuse(format!(
                "the copy of {name}.{stream} ended unsynced"
            )));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "phase_tests.rs"]
pub(crate) mod tests;
