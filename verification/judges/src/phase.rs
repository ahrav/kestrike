use std::fs::File;
use std::io::{self, Read, Write};
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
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

/// Writes `text` into a new file at `path` and syncs it. On a write or sync error, `written`
/// attempts to remove the file it created and names a removal that failed.
fn written(path: &Path, text: &str, sync: Sync) -> Judged<()> {
    let mut file = create(path)?;
    let done = file.write_all(text.as_bytes()).and_then(|()| sync(&file));
    done.map_err(|error| {
        let kept = match std::fs::remove_file(path) {
            Ok(()) => String::new(),
            Err(removal) => format!(", and removing it failed: {removal}"),
        };
        refuse(format!("{}: {error}{kept}", path.display()))
    })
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

fn pidfd(pid: libc::pid_t) -> io::Result<OwnedFd> {
    // SAFETY: `pidfd_open` takes two integer operands, passed at the width of C's `long`.
    let fd = unsafe {
        libc::syscall(
            libc::SYS_pidfd_open,
            libc::c_long::from(pid),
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
    // flags; each operand is passed at the width of C's `long`.
    let sent = unsafe {
        libc::syscall(
            libc::SYS_pidfd_send_signal,
            libc::c_long::from(pin.as_raw_fd()),
            libc::c_long::from(signal),
            std::ptr::null::<libc::siginfo_t>() as libc::c_long,
            libc::c_long::from(flags),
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
}

impl Owned {
    fn take(child: Child) -> Judged<Owned> {
        let pid = child.id() as libc::pid_t;
        let pin = match pidfd(pid) {
            Ok(pin) => pin,
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => {
                return Err(refuse(format!(
                    "opening a process descriptor of process {pid}: another waiter reaped it"
                )));
            }
            Err(error) => {
                // SAFETY: `kill(-pid, ...)` requires the child to remain unreaped through the
                // call so its PID still identifies its process group.
                unsafe { libc::kill(-pid, libc::SIGKILL) };
                let mut child = child;
                let _ = thread::Builder::new().spawn(move || child.wait());
                return Err(refuse(format!(
                    "opening a process descriptor of process {pid}: {error}"
                )));
            }
        };
        let mut owned = Owned {
            pid,
            pin: Some(pin),
        };
        let Some(pin) = &owned.pin else {
            return Err(refuse(format!("process {pid} has no descriptor")));
        };
        if let Err(error) = waited(pin, UNREAPED) {
            if error.raw_os_error() == Some(libc::ECHILD) {
                owned.pin = None;
            }
            return Err(refuse(format!("waiting for process {pid}: {error}")));
        }
        match signalled(pin, 0, libc::PIDFD_SIGNAL_PROCESS_GROUP) {
            Err(error) if error.raw_os_error() != Some(libc::ESRCH) => Err(refuse(format!(
                "signalling the group of process {pid} through its descriptor, which takes \
                 Linux 6.9: {error}"
            ))),
            _ => Ok(owned),
        }
    }

    fn signal(&self, signal: libc::c_int) {
        if let Some(pin) = &self.pin {
            let _ = signalled(pin, signal, libc::PIDFD_SIGNAL_PROCESS_GROUP);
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
        let Some(pin) = self.pin.take() else {
            return Ok(());
        };
        loop {
            match waited(&pin, libc::WEXITED) {
                Ok(None) => {}
                Err(error) if error.raw_os_error() == Some(libc::ECHILD) => {
                    return Err(refuse(format!(
                        "reaping process {pid}: another waiter reaped it"
                    )));
                }
                Err(error) => return Err(refuse(format!("reaping process {pid}: {error}"))),
                Ok(Some(_)) => return Ok(()),
            }
        }
    }

    fn hand_off(&mut self) {
        if let Some(pin) = self.pin.take() {
            let _ = thread::Builder::new()
                .spawn(move || while let Ok(None) = waited(&pin, libc::WEXITED) {});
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
    Synced(usize, io::Result<()>),
    Noted(io::Result<()>),
}

type Sync = fn(&File) -> io::Result<()>;

#[derive(Clone, Copy)]
struct Seams {
    stream: Sync,
    record: Sync,
    start: fn(usize) -> io::Result<()>,
    opened: fn(),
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
};

fn capture(from: &mut impl Read, mut to: &File, limit: u64) -> io::Result<()> {
    let kept = io::copy(&mut from.by_ref().take(limit + 1), &mut to)?;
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
    thread::Builder::new().spawn(move || match capture(&mut from, &to, READ_LIMIT) {
        Ok(()) => {
            let _ = done.send(Event::Ended(index, Ok(())));
            let _ = done.send(Event::Synced(index, (seams.stream)(&to)));
        }
        Err(error) => {
            let _ = done.send(Event::Ended(index, Err(error)));
            let _ = io::copy(&mut from, &mut io::sink());
        }
    })
}

fn noter(
    pid: libc::pid_t,
    mut to: File,
    sync: Sync,
    done: mpsc::Sender<Event>,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().spawn(move || {
        let noted = to
            .write_all(format!("{pid}\n").as_bytes())
            .and_then(|()| sync(&to));
        let _ = done.send(Event::Noted(noted));
    })
}

fn command(program: &str, args: &[String], phase: &Phase) -> Command {
    let mut command = Command::new(program);
    command
        .args(args)
        .current_dir(phase.cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .process_group(0);
    for key in PASSED {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.envs(phase.env.iter().map(|(key, value)| (key, value)));
    let parent = std::process::id() as libc::pid_t;
    let (killed, zero) = (libc::SIGKILL as libc::c_ulong, 0 as libc::c_ulong);
    // SAFETY: the hook runs in the forked child ahead of `exec`. It allocates nothing and makes
    // only the system calls `prctl` and `getppid`, with `prctl`'s four operands at the width of
    // C's `unsigned long`. The parent check after `prctl` finds a judge that died before the
    // parent-death signal was armed.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, killed, zero, zero, zero) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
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
    waitable()?;
    let status = file(dir, name, "status");
    let stop = |status: &Path| -> Judged<Option<Status>> {
        let Some(stop) = stopped(context.stop) else {
            return Ok(None);
        };
        let sent = Status::Sent(stop.map_err(refuse)?);
        written(status, &sent.line(), seams.record)?;
        Ok(Some(sent))
    };
    if let Some(sent) = stop(&status)? {
        return Ok(sent);
    }
    let out = create(&file(dir, name, "out"))?;
    let mut err = create(&file(dir, name, "err"))?;
    let pgid = create(&file(dir, name, "pgid"))?;
    (seams.opened)();
    if let Some(sent) = stop(&status)? {
        return Ok(sent);
    }
    let spawned = Instant::now();
    let deadline = spawned
        .checked_add(Duration::from_secs(seconds))
        .ok_or_else(range)?;
    let mut command = command(program, args, phase);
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
    let mut owned = Owned::take(child)?;
    let (Some(stdout), Some(stderr)) = piped else {
        return Err(refuse(format!("the {name} phase's streams are not piped")));
    };
    let [out, err, pgid] = files;
    let (done, events) = mpsc::channel();
    let unstarted =
        |what: &str, error| refuse(format!("starting {what} of the {name} phase: {error}"));
    let copy = |error| unstarted("a stream copy", error);
    let first = copier(0, stdout, out, seams, done.clone()).map_err(copy)?;
    let second = copier(1, stderr, err, seams, done.clone()).map_err(copy)?;
    noter(owned.pid, pgid, seams.record, done)
        .map_err(|error| unstarted("the group id's record", error))?;
    let (status, streams) = watch(
        &mut owned,
        deadline,
        context,
        name,
        &events,
        &[first, second],
    )?;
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
    let mut sent: Option<(Result<i32, String>, Instant)> = None;
    let mut killed: Option<Instant> = None;
    loop {
        if observed.is_none() {
            observed = owned.observe()?;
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
                        owned.signal(libc::SIGTERM);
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
                    owned.signal(libc::SIGKILL);
                    killed = Some(now);
                }
                Some(at) if now.duration_since(at) >= grace => break,
                _ => {}
            }
        }
        thread::sleep(POLL);
    }
    owned.signal(libc::SIGKILL);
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
        streams.noted.is_none() || (waits && streams.synced.iter().any(Option::is_none))
    };
    let absorb = |streams: &mut Streams, event: Event| -> Judged<()> {
        match event {
            Event::Synced(index, result) => streams.synced[index] = Some(result),
            Event::Noted(result) => streams.noted = Some(result),
            Event::Ended(index, Err(error)) => {
                let stream = STREAMS[index];
                return Err(refuse(format!("the stream {name}.{stream}: {error}")));
            }
            Event::Ended(_, Ok(())) => {}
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
