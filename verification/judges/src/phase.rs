use std::fs::File;
use std::io::{self, Read, Write};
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
    let mut file = create(path)?;
    file.write_all(text.as_bytes())
        .and_then(|()| file.sync_all())
        .map_err(|error| refuse(format!("{}: {error}", path.display())))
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

fn signal_group(group: libc::pid_t, signal: libc::c_int) {
    // SAFETY: `kill` takes integer arguments. If the process group no longer exists, `kill`
    // returns -1 and sets `errno` to `ESRCH`.
    unsafe { libc::kill(-group, signal) };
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

fn exited(pid: libc::pid_t) -> io::Result<Option<Status>> {
    // SAFETY: an all-zero `siginfo_t` is a valid value for `waitid` to fill.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` is a live, writable `siginfo_t`.
    let got = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
    if got != 0 {
        let error = io::Error::last_os_error();
        if error.kind() == io::ErrorKind::Interrupted {
            return Ok(None);
        }
        return Err(error);
    }
    // SAFETY: `waitid` returned 0, so `info` holds a child's state or a zero `si_pid`.
    if unsafe { info.si_pid() } == 0 {
        return Ok(None);
    }
    // SAFETY: `si_pid` is set, so `si_status` holds the child's exit code or signal.
    decode(info.si_code, unsafe { info.si_status() })
}

/// On early return or unwind, an armed `Owned` sends SIGKILL to the process group and calls
/// `Child::wait`.
struct Owned {
    child: Child,
    armed: bool,
}

impl Owned {
    fn pid(&self) -> libc::pid_t {
        self.child.id() as libc::pid_t
    }

    fn reap(&mut self) {
        self.armed = false;
        let _ = self.child.wait();
    }
}

impl Drop for Owned {
    fn drop(&mut self) {
        if self.armed {
            signal_group(self.pid(), libc::SIGKILL);
            self.reap();
        }
    }
}

enum Event {
    Ended(usize, io::Result<()>),
    Synced(usize, io::Result<()>),
}

type Sync = fn(&File) -> io::Result<()>;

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
    sync: Sync,
    done: mpsc::Sender<Event>,
) -> io::Result<thread::JoinHandle<()>> {
    thread::Builder::new().spawn(move || match capture(&mut from, &to, READ_LIMIT) {
        Ok(()) => {
            let _ = done.send(Event::Ended(index, Ok(())));
            let _ = done.send(Event::Synced(index, sync(&to)));
        }
        Err(error) => {
            let _ = done.send(Event::Ended(index, Err(error)));
            let _ = io::copy(&mut from, &mut io::sink());
        }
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

pub fn run(phase: &Phase, context: &Context, clock: &mut Clock) -> Judged<Status> {
    run_with(phase, context, clock, File::sync_all)
}

fn run_with(phase: &Phase, context: &Context, clock: &mut Clock, sync: Sync) -> Judged<Status> {
    let (dir, name) = (context.dir, phase.name);
    if !leaf(name) {
        return Err(refuse(format!(
            "the phase name {name:?} is not one path component"
        )));
    }
    let Some((program, args)) = phase.argv.split_first() else {
        return Err(refuse(format!("the {name} phase has no program")));
    };
    waitable()?;
    let spawned = Instant::now();
    let seconds = phase.seconds;
    let deadline = spawned
        .checked_add(Duration::from_secs(seconds))
        .ok_or_else(|| {
            refuse(format!(
                "the {name} phase's deadline of {seconds} seconds is out of range"
            ))
        })?;
    let out = create(&file(dir, name, "out"))?;
    let mut err = create(&file(dir, name, "err"))?;
    let mut command = command(program, args, phase);
    clock.first.get_or_insert((spawned, SystemTime::now()));
    let child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let _ = writeln!(err, "{program}: {error}");
            let written = write(&file(dir, name, "status"), &Status::Unstarted.line());
            clock.last = Some(Instant::now());
            return written.map(|()| Status::Unstarted);
        }
    };
    let mut owned = Owned { child, armed: true };
    let supervised = supervise(&mut owned, deadline, phase, context, [out, err], sync);
    clock.last = Some(Instant::now());
    supervised
}

fn supervise(
    owned: &mut Owned,
    deadline: Instant,
    phase: &Phase,
    context: &Context,
    files: [File; 2],
    sync: Sync,
) -> Judged<Status> {
    let (dir, name) = (context.dir, phase.name);
    let pid = owned.pid();
    let pgid = file(dir, name, "pgid");
    let unsynced = |error: io::Error| refuse(format!("{}: {error}", pgid.display()));
    let mut held = create(&pgid)?;
    held.write_all(format!("{pid}\n").as_bytes())
        .map_err(unsynced)?;
    let (done, events) = mpsc::channel();
    let [out, err] = files;
    let (Some(stdout), Some(stderr)) = (owned.child.stdout.take(), owned.child.stderr.take())
    else {
        return Err(refuse(format!("the {name} phase's streams are not piped")));
    };
    let unstarted = |error| {
        refuse(format!(
            "starting a stream copy of the {name} phase: {error}"
        ))
    };
    let first = copier(0, stdout, out, sync, done.clone()).map_err(unstarted)?;
    let second = copier(1, stderr, err, sync, done).map_err(unstarted)?;
    let (status, synced) = watch(owned, deadline, context, name, &events, &[first, second])?;
    if !matches!(status, Status::Sent(_)) {
        settled(&events, synced, context.grace, name)?;
    }
    held.sync_all().map_err(unsynced)?;
    write(&file(dir, name, "status"), &status.line())?;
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
                Event::Synced(index, synced) => self.synced[index] = Some(synced),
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

fn observe(owned: &mut Owned) -> Judged<Option<Status>> {
    let pid = owned.pid();
    exited(pid).map_err(|error| {
        if error.raw_os_error() == Some(libc::ECHILD) {
            owned.armed = false;
        }
        refuse(format!("waiting for process {pid}: {error}"))
    })
}

type Watched = (Status, [Option<io::Result<()>>; 2]);

fn watch(
    owned: &mut Owned,
    deadline: Instant,
    context: &Context,
    name: &str,
    events: &mpsc::Receiver<Event>,
    readers: &[thread::JoinHandle<()>; 2],
) -> Judged<Watched> {
    let pid = owned.pid();
    let grace = Duration::from_secs(context.grace);
    let mut observed = None;
    let mut streams = Streams::default();
    let mut sent: Option<(Result<i32, String>, Instant)> = None;
    let mut killed: Option<Instant> = None;
    loop {
        if observed.is_none() {
            observed = observe(owned)?;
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
                        signal_group(pid, libc::SIGTERM);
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
                    signal_group(pid, libc::SIGKILL);
                    killed = Some(now);
                }
                Some(at) if now.duration_since(at) >= grace => break,
                _ => {}
            }
        }
        thread::sleep(POLL);
    }
    signal_group(pid, libc::SIGKILL);
    if observed.is_none() {
        observed = observe(owned)?;
    }
    let Some(end) = observed else {
        owned.armed = false;
        return Err(refuse(format!("process {pid} outlived its SIGKILL")));
    };
    owned.reap();
    let status = match sent {
        None => end,
        Some((Ok(code), _)) => Status::Sent(code),
        Some((Err(fault), _)) => return Err(refuse(fault)),
    };
    Ok((status, streams.synced))
}

fn settled(
    events: &mpsc::Receiver<Event>,
    mut synced: [Option<io::Result<()>>; 2],
    grace: u64,
    name: &str,
) -> Judged<()> {
    let (bound, began) = (Duration::from_secs(grace), Instant::now());
    while synced.iter().any(Option::is_none) {
        match events.recv_timeout(bound.saturating_sub(began.elapsed())) {
            Ok(Event::Synced(index, result)) => synced[index] = Some(result),
            Ok(Event::Ended(..)) => {}
            Err(_) => {
                return Err(refuse(format!(
                    "the {name} phase's streams did not sync within {grace} seconds"
                )));
            }
        }
    }
    for (stream, result) in STREAMS.iter().zip(synced) {
        if let Some(Err(error)) = result {
            return Err(refuse(format!("syncing {name}.{stream}: {error}")));
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "phase_tests.rs"]
pub(crate) mod tests;
