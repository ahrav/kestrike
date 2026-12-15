use std::ffi::{CString, OsString};
use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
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
/// of the judge's own stop (124, 130 or 143), or a spawn that failed.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Exited(i32),
    Signaled(i32),
    Sent(i32),
    Unstarted,
}

impl Status {
    pub fn line(self) -> String {
        match self {
            Status::Exited(code) => format!("exit {code}\n"),
            Status::Signaled(signal) => format!("signal {signal}\n"),
            Status::Sent(code) => format!("sent {code}\n"),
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
            _ => return None,
        };
        let known = match status {
            Status::Exited(code) => (0..=255).contains(&code),
            Status::Signaled(signal) => (1..=64).contains(&signal),
            Status::Sent(code) => [124, 128 + libc::SIGINT, 128 + libc::SIGTERM].contains(&code),
            Status::Unstarted => true,
        };
        (known && status.line() == text).then_some(status)
    }
}

#[derive(Default)]
pub struct Clock {
    pub first: Option<(Instant, SystemTime)>,
    pub last: Option<Instant>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sink {
    Pipe,
    File,
}

pub struct Phase<'a> {
    pub name: &'a str,
    pub argv: &'a [String],
    pub program: Option<&'a Path>,
    pub cwd: &'a Path,
    pub env: &'a [(String, String)],
    pub seconds: u64,
    pub sink: Sink,
}

pub struct Context<'a> {
    pub dir: &'a Path,
    pub grace: u64,
    pub stop: &'a AtomicI32,
    pub path: Option<&'a std::ffi::OsStr>,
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
}

impl Owned {
    fn take(child: Child, send: Signaller) -> Judged<Owned> {
        let pid = child.id() as libc::pid_t;
        let pin = match pidfd(pid) {
            Ok(pin) => pin,
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                return Err(refuse(format!(
                    "opening a process descriptor of process {pid}: another waiter reaped it"
                )));
            }
            Err(error) => {
                // SAFETY: `kill(pid, ...)` and `kill(-pid, ...)` require the child to remain
                // unreaped through the calls, so its PID still names it and its process group.
                unsafe {
                    libc::kill(pid, libc::SIGKILL);
                    libc::kill(-pid, libc::SIGKILL);
                }
                let mut child = child;
                let _ = thread::Builder::new().spawn(move || {
                    masked();
                    child.wait()
                });
                return Err(refuse(format!(
                    "opening a process descriptor of process {pid}: {error}"
                )));
            }
        };
        let mut owned = Owned {
            pid,
            pin: Some(pin),
            send,
        };
        let Some(pin) = &owned.pin else {
            return Err(refuse(format!("process {pid} has no descriptor")));
        };
        if let Err(error) = waited(pin, UNREAPED) {
            if error.raw_os_error() == Some(libc::ECHILD) {
                owned.kill();
                owned.pin = None;
            }
            return Err(refuse(format!("waiting for process {pid}: {error}")));
        }
        match send(pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => {
                // SAFETY: the child is unreaped, so its PID still names its process group.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
                Err(refuse(format!(
                    "signalling the group of process {pid} through its descriptor, which takes \
                     Linux 6.9: {error}"
                )))
            }
            _ => Ok(owned),
        }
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
        if let Some(pin) = self.pin.take() {
            let _ = thread::Builder::new().spawn(move || {
                masked();
                while let Ok(None) = waited(&pin, libc::WEXITED) {}
            });
        }
    }

    /// The unreaped child reserves its PID and keeps its process group ID stable during the
    /// probe. `emptied` treats the group as empty once a signal 0 to it through the child's
    /// descriptor returns `ESRCH`, or once `/proc` lists at least one member and every listed
    /// member is dead.
    fn emptied(&self, grace: u64, name: &str) -> Judged<()> {
        let pid = self.pid;
        let Some(pin) = &self.pin else {
            return Err(refuse(format!(
                "the {name} phase's process {pid} was reaped before its group's probe"
            )));
        };
        let until = Instant::now().checked_add(Duration::from_secs(grace));
        loop {
            match (self.send)(pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP) {
                Err(error) if error.raw_os_error() == Some(libc::ESRCH) => return Ok(()),
                Err(error) => {
                    return Err(refuse(format!(
                        "probing the group of process {pid}: {error}"
                    )));
                }
                Ok(()) => {}
            }
            if members(Path::new("/proc"), pid) == Some(Members::Dead) {
                return Ok(());
            }
            if until.is_none_or(|until| Instant::now() >= until) {
                return Err(refuse(format!(
                    "the {name} phase's process group {pid} outlived its SIGKILL"
                )));
            }
            thread::sleep(POLL);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Members {
    Dead,
    Live,
    Unlisted,
}

fn dead(state: &[u8]) -> bool {
    matches!(state, b"Z" | b"X")
}

/// `fields` locates the final `)` because the command name can contain spaces and `)` bytes.
fn fields(line: &[u8]) -> Option<(&[u8], libc::pid_t)> {
    let end = line.iter().rposition(|&byte| byte == b')')?;
    let mut fields = line.get(end + 2..)?.split(|&byte| byte == b' ');
    let (state, _, group) = (fields.next()?, fields.next()?, fields.next()?);
    let group = std::str::from_utf8(group).ok()?.parse().ok()?;
    Some((state, group))
}

fn gone(error: &io::Error) -> bool {
    error.kind() == io::ErrorKind::NotFound || error.raw_os_error() == Some(libc::ESRCH)
}

fn threads(process: &Path) -> Option<bool> {
    let listed = match std::fs::read_dir(process.join("task")) {
        Ok(listed) => listed,
        Err(error) if gone(&error) => return Some(true),
        Err(_) => return None,
    };
    for task in listed {
        let line = match std::fs::read(task.ok()?.path().join("stat")) {
            Ok(line) => line,
            Err(error) if gone(&error) => continue,
            Err(_) => return None,
        };
        if !dead(fields(&line)?.0) {
            return Some(false);
        }
    }
    Some(true)
}

/// A listed member of `group` is dead when its state and the state of each of its threads is `Z`
/// or `X`. `members` skips vanished processes and threads and returns `None` on other read
/// errors or malformed `stat` fields.
fn members(proc: &Path, group: libc::pid_t) -> Option<Members> {
    let mut listed = 0_usize;
    for entry in std::fs::read_dir(proc).ok()? {
        let entry = entry.ok()?;
        if !entry.file_name().as_bytes().iter().all(u8::is_ascii_digit) {
            continue;
        }
        let line = match std::fs::read(entry.path().join("stat")) {
            Ok(line) => line,
            Err(error) if gone(&error) => continue,
            Err(_) => return None,
        };
        let (state, member) = fields(&line)?;
        if member != group {
            continue;
        }
        listed += 1;
        if !dead(state) || !threads(&entry.path())? {
            return Some(Members::Live);
        }
    }
    Some(if listed == 0 {
        Members::Unlisted
    } else {
        Members::Dead
    })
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
    process: fn() -> u32,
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
    process: std::process::id,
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

fn capture(from: &mut impl Read, mut to: &File, limit: u64) -> io::Result<()> {
    let mut bounded = from.by_ref().take(limit + 1);
    loop {
        match io::copy(&mut bounded, &mut to) {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
            copied => break copied.map(drop)?,
        }
    }
    let kept = limit + 1 - bounded.limit();
    if kept > limit {
        return Err(io::Error::other(format!("more than {limit} bytes")));
    }
    Ok(())
}

fn copier(
    index: usize,
    mut from: impl Read + Send + 'static,
    to: File,
    seams: Seams,
    done: mpsc::Sender<Event>,
) -> io::Result<thread::JoinHandle<()>> {
    (seams.start)(index)?;
    thread::Builder::new().spawn(move || {
        masked();
        match capture(&mut from, &to, READ_LIMIT) {
            Ok(()) => {
                let _ = done.send(Event::Ended(index, Ok(())));
                let _ = done.send(Event::Synced(index, (seams.stream)(&to)));
            }
            Err(error) => {
                let _ = done.send(Event::Ended(index, Err(error)));
                let _ = io::copy(&mut from, &mut io::sink());
            }
        }
    })
}

fn noter(
    pid: libc::pid_t,
    mut to: File,
    sync: Flush,
    done: mpsc::Sender<Event>,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().spawn(move || {
        masked();
        let noted = to
            .write_all(format!("{pid}\n").as_bytes())
            .and_then(|()| sync(&to));
        let _ = done.send(Event::Noted(noted));
    })
}

fn environment(phase: &Phase, context: &Context) -> Vec<(OsString, OsString)> {
    let mut env: Vec<(OsString, OsString)> = PASSED
        .iter()
        .filter_map(|key| std::env::var_os(key).map(|value| (OsString::from(key), value)))
        .collect();
    if let Some(path) = context.path {
        env.retain(|(held, _)| held != "PATH");
        env.push((OsString::from("PATH"), path.to_owned()));
    }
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

fn command(program: &str, args: &[String], phase: &Phase, context: &Context) -> Command {
    let env = environment(phase, context);
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(phase.cwd)
        .env_clear()
        .envs(env.iter().map(|(key, value)| (key, value)))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    let paths = match phase.program {
        Some(located) => cstring(located.as_os_str()).into_iter().collect(),
        None => candidates(program, &env, phase.cwd),
    };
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
    // SAFETY: `pre_exec` runs the hook in the forked child.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, killed, zero, zero, zero) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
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
    command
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
    if (seams.process)() == 1 {
        return Err(refuse(
            "the judge runs as PID 1, which takes the system's orphans and ignores each signal it \
             has no handler for",
        ));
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
    let mut command = command(program, args, phase, context);
    if phase.sink == Sink::File {
        let handed = |opened: &File, suffix: &str| -> Judged<Stdio> {
            let shown = file(dir, name, suffix);
            opened
                .try_clone()
                .map(Stdio::from)
                .map_err(|error| refuse(format!("{}: {error}", shown.display())))
        };
        command
            .stdout(handed(&out, "out")?)
            .stderr(handed(&err, "err")?);
    }
    if let Some(sent) = stop(&status)? {
        return Ok(sent);
    }
    let spawned = Instant::now();
    let deadline = spawned
        .checked_add(Duration::from_secs(seconds))
        .ok_or_else(range)?;
    clock.first.get_or_insert((spawned, SystemTime::now()));
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let noted = writeln!(err, "{program}: {error}").and_then(|()| (seams.record)(&err));
            clock.last = Some(Instant::now());
            let shown = file(dir, name, "err");
            noted.map_err(|error| refuse(format!("{}: {error}", shown.display())))?;
            if let Some(sent) = stop(&status)? {
                return Ok(sent);
            }
            written(&status, &Status::Unstarted.line(), seams.record)?;
            return Ok(Status::Unstarted);
        }
    };
    let supervised = supervise(child, deadline, phase, context, [out, err, pgid], seams);
    clock.last = Some(Instant::now());
    supervised
}

fn supervise(
    mut child: Child,
    deadline: Instant,
    phase: &Phase,
    context: &Context,
    files: [File; 3],
    seams: Seams,
) -> Judged<Status> {
    let (dir, name) = (context.dir, phase.name);
    let piped = (child.stdout.take(), child.stderr.take());
    let mut owned = Owned::take(child, seams.signal)?;
    let [out, err, pgid] = files;
    let (done, events) = mpsc::channel();
    let unstarted =
        |what: &str, error| refuse(format!("starting {what} of the {name} phase: {error}"));
    let copy = |error| unstarted("a stream copy", error);
    let (readers, kept) = match (phase.sink, piped) {
        (Sink::Pipe, (Some(stdout), Some(stderr))) => {
            let first = copier(0, stdout, out, seams, done.clone()).map_err(copy)?;
            let second = copier(1, stderr, err, seams, done.clone()).map_err(copy)?;
            (vec![first, second], None)
        }
        (Sink::File, (None, None)) => (Vec::new(), Some([out, err])),
        _ => {
            return Err(refuse(format!(
                "the {name} phase's streams do not match its sink"
            )));
        }
    };
    noter(owned.pid, pgid, seams.record, done)
        .map_err(|error| unstarted("the group id's record", error))?;
    let (status, mut streams) = watch(
        &mut owned, deadline, context, name, &events, &readers, phase.sink,
    )?;
    for (index, kept) in kept.iter().flatten().enumerate() {
        streams.synced[index] = Some((seams.stream)(kept));
    }
    let waits = !matches!(status, Status::Sent(_));
    settled(&events, streams, waits, context.grace, name)?;
    written(&file(dir, name, "status"), &status.line(), seams.record)?;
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
    noted: Option<io::Result<()>>,
    fault: Option<String>,
}

impl Streams {
    fn take(&mut self, events: &mpsc::Receiver<Event>, name: &str) {
        for event in events.try_iter() {
            match event {
                Event::Ended(index, Ok(())) => self.ended[index] = true,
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
        readers: &[thread::JoinHandle<()>],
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

    fn done(&self, readers: &[thread::JoinHandle<()>]) -> bool {
        (0..2).all(|index| {
            let finished = readers
                .get(index)
                .is_some_and(thread::JoinHandle::is_finished);
            self.ended[index] || (self.faulted[index] && finished)
        })
    }
}

fn watch(
    owned: &mut Owned,
    deadline: Instant,
    context: &Context,
    name: &str,
    events: &mpsc::Receiver<Event>,
    readers: &[thread::JoinHandle<()>],
    sink: Sink,
) -> Judged<(Status, Streams)> {
    let pid = owned.pid;
    let grace = Duration::from_secs(context.grace);
    let mut observed = None;
    let mut streams = Streams {
        ended: [sink == Sink::File; 2],
        ..Streams::default()
    };
    let mut sent: Option<(Result<i32, String>, Instant)> = None;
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
            let due = (now >= deadline).then_some(Ok(124));
            let reason = streams
                .fault
                .take()
                .map(Err)
                .or_else(|| stopped(context.stop))
                .or(due);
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
    let emptied = match (sink, observed) {
        (Sink::File, Some(_)) => owned.emptied(context.grace, name),
        _ => Ok(()),
    };
    match observed {
        Some(_) => owned.reap()?,
        None => owned.hand_off(),
    }
    let sent = sent.map(|(reason, _)| reason);
    let status = concluded(sent, observed, streams.fault.take(), pid)?;
    emptied?;
    Ok((status, streams))
}

/// A fault after the judge's own stop refuses the phase. A judge-issued stop code takes
/// precedence over the child's observed status. The child's status determines the phase result
/// when both `sent` and `fault` are `None`.
fn concluded(
    sent: Option<Result<i32, String>>,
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
        (Some(Ok(code)), _) => Ok(Status::Sent(code)),
        (None, Some(end)) => Ok(end),
        (None, None) => Err(refuse(format!("process {pid} outlived its SIGKILL"))),
    }
}

fn settled(
    events: &mpsc::Receiver<Event>,
    mut streams: Streams,
    waits: bool,
    grace: u64,
    name: &str,
) -> Judged<()> {
    let (bound, began) = (Duration::from_secs(grace.max(1)), Instant::now());
    let pending = |streams: &Streams| {
        streams.noted.is_none()
            || (0..2)
                .any(|index| streams.synced[index].is_none() && (waits || streams.ended[index]))
    };
    let absorb = |streams: &mut Streams, event: Event| -> Judged<()> {
        match event {
            Event::Synced(index, result) => streams.synced[index] = Some(result),
            Event::Noted(result) => streams.noted = Some(result),
            Event::Ended(index, Err(error)) => {
                let stream = STREAMS[index];
                return Err(refuse(format!("the stream {name}.{stream}: {error}")));
            }
            Event::Ended(index, Ok(())) => streams.ended[index] = true,
        }
        Ok(())
    };
    while pending(&streams) {
        match events.recv_timeout(bound.saturating_sub(began.elapsed())) {
            Ok(event) => absorb(&mut streams, event)?,
            Err(_) => {
                return Err(refuse(format!(
                    "the {name} phase's records did not sync within {grace} seconds"
                )));
            }
        }
    }
    for event in events.try_iter() {
        absorb(&mut streams, event)?;
    }
    if let Some(Err(error)) = streams.noted {
        return Err(refuse(format!("recording the group id of {name}: {error}")));
    }
    for (stream, result) in STREAMS.iter().zip(streams.synced) {
        if let Some(Err(error)) = result {
            return Err(refuse(format!("syncing {name}.{stream}: {error}")));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "phase_tests.rs"]
pub(crate) mod tests;
