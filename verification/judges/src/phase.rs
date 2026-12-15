//! Runs one phase of a judge run: a child in a process group of its own, with its streams
//! copied to `<name>.out` and `<name>.err`, its group id in `<name>.pgid` and its end in
//! `<name>.status`.
//!
//! The phase's deadline runs on [`Instant`], from the spawn to the child's exit and the end of
//! both streams. The phase sends SIGTERM to the group at the deadline or on a judge stop
//! signal, then sends SIGKILL after `Context::grace` seconds. It records 124 for a deadline or
//! 128 plus the stop signal number in place of the child's own end. The child's exit is
//! observed with `WNOWAIT` and reaped only after the last signal to its group, so the group
//! id stays the child's while the phase signals it.

use std::fs::File;
use std::io::{self, Read, Write};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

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
/// of the judge's own stop (124, 130 or 143), a spawn that failed, or a phase whose streams or
/// process group failed their checks after the child's end.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Exited(i32),
    Signaled(i32),
    Sent(i32),
    Unstarted,
    Failed,
}

impl Status {
    pub fn line(self) -> String {
        match self {
            Status::Exited(code) => format!("exit {code}\n"),
            Status::Signaled(signal) => format!("signal {signal}\n"),
            Status::Sent(code) => format!("sent {code}\n"),
            Status::Unstarted => "unstarted\n".to_owned(),
            Status::Failed => "failed\n".to_owned(),
        }
    }

    pub fn parse(text: &str) -> Option<Status> {
        let line = text.strip_suffix('\n')?;
        let status = match line.split_once(' ') {
            None if line == "unstarted" => Status::Unstarted,
            None if line == "failed" => Status::Failed,
            Some(("exit", number)) => Status::Exited(number.parse().ok()?),
            Some(("signal", number)) => Status::Signaled(number.parse().ok()?),
            Some(("sent", number)) => Status::Sent(number.parse().ok()?),
            _ => return None,
        };
        let known = match status {
            Status::Exited(code) => (0..=255).contains(&code),
            Status::Signaled(signal) => (1..=64).contains(&signal),
            Status::Sent(code) => [124, 128 + libc::SIGINT, 128 + libc::SIGTERM].contains(&code),
            Status::Unstarted | Status::Failed => true,
        };
        (known && status.line() == text).then_some(status)
    }
}

#[derive(Default)]
pub struct Clock {
    pub first: Option<(Instant, SystemTime)>,
    pub last: Option<Instant>,
}

/// With `Sink::Pipe`, the phase copies each pipe to `<name>.out` or `<name>.err`, and normal
/// completion requires the child's exit and the end of both copies. With `Sink::File`, the child
/// writes those files directly, and normal completion requires the child's exit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sink {
    Pipe,
    File,
}

pub struct Phase<'a> {
    pub name: &'a str,
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a [(String, String)],
    pub seconds: u64,
    pub sink: Sink,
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

fn signal_group(group: libc::pid_t, signal: libc::c_int) {
    // SAFETY: `kill` takes integer arguments. If the process group no longer exists, `kill`
    // returns -1 and sets `errno` to `ESRCH`.
    unsafe { libc::kill(-group, signal) };
}

fn exited(pid: libc::pid_t) -> io::Result<Option<Status>> {
    // SAFETY: an all-zero `siginfo_t` is a valid value for `waitid` to fill.
    let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
    let flags = libc::WEXITED | libc::WNOHANG | libc::WNOWAIT;
    // SAFETY: `info` is a live, writable `siginfo_t`.
    let got = unsafe { libc::waitid(libc::P_PID, pid as libc::id_t, &mut info, flags) };
    if got != 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: `waitid` returned 0, so `info` holds a child's state or a zero `si_pid`.
    if unsafe { info.si_pid() } == 0 {
        return Ok(None);
    }
    // SAFETY: `si_pid` is set, so `si_status` holds the child's exit code or signal.
    let value = unsafe { info.si_status() };
    Ok(Some(match info.si_code {
        libc::CLD_EXITED => Status::Exited(value),
        _ => Status::Signaled(value),
    }))
}

fn reap(pid: libc::pid_t) {
    let mut status = 0;
    // SAFETY: `status` is a live `c_int`; the child has exited, so the call returns at once.
    unsafe { libc::waitpid(pid, &mut status, 0) };
}

fn copier(
    mut from: impl Read + Send + 'static,
    mut to: File,
    done: mpsc::Sender<io::Result<()>>,
) -> thread::JoinHandle<()> {
    thread::spawn(move || {
        let copied = io::copy(&mut from, &mut to).and_then(|_| to.sync_all());
        let _ = done.send(copied);
    })
}

pub fn run(phase: &Phase, context: &Context, clock: &mut Clock) -> Judged<Status> {
    let (dir, name) = (context.dir, phase.name);
    let out = create(&file(dir, name, "out"))?;
    let err = create(&file(dir, name, "err"))?;
    let stdio = |opened: &File, suffix: &str| -> Judged<Stdio> {
        let shown = file(dir, name, suffix);
        opened
            .try_clone()
            .map(Stdio::from)
            .map_err(|error| refuse(format!("{}: {error}", shown.display())))
    };
    let (stdout, stderr) = match phase.sink {
        Sink::Pipe => (Stdio::piped(), Stdio::piped()),
        Sink::File => (stdio(&out, "out")?, stdio(&err, "err")?),
    };
    let mut command = Command::new(&phase.argv[0]);
    command
        .args(&phase.argv[1..])
        .current_dir(phase.cwd)
        .env_clear()
        .stdin(Stdio::null())
        .stdout(stdout)
        .stderr(stderr)
        .process_group(0);
    for key in PASSED {
        if let Some(value) = std::env::var_os(key) {
            command.env(key, value);
        }
    }
    command.envs(phase.env.iter().map(|(key, value)| (key, value)));
    let parent = std::process::id() as libc::pid_t;
    // SAFETY: In the forked child, the parent PID check detects reparenting that occurred
    // before `prctl` armed the parent-death signal.
    unsafe {
        command.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
    let spawned = Instant::now();
    clock.first.get_or_insert((spawned, SystemTime::now()));
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            let mut err = err;
            let _ = writeln!(err, "{}: {error}", phase.argv[0]);
            write(&file(dir, name, "status"), &Status::Unstarted.line())?;
            clock.last = Some(Instant::now());
            return Ok(Status::Unstarted);
        }
    };
    let pid = child.id() as libc::pid_t;
    if let Err(failure) = write(&file(dir, name, "pgid"), &format!("{pid}\n")) {
        signal_group(pid, libc::SIGKILL);
        let _ = child.wait();
        return Err(failure);
    }
    let (done, ended) = mpsc::channel();
    let (readers, kept) = match phase.sink {
        Sink::Pipe => {
            let readers = vec![
                copier(
                    child.stdout.take().expect("piped stdout"),
                    out,
                    done.clone(),
                ),
                copier(child.stderr.take().expect("piped stderr"), err, done),
            ];
            (readers, Vec::new())
        }
        Sink::File => (Vec::new(), vec![out, err]),
    };
    let watched = watch(pid, phase.seconds, context, &ended, readers.len());
    clock.last = Some(Instant::now());
    let (status, copies) = watched?;
    let streams = match status {
        Status::Sent(_) => Ok(()),
        _ => joined(readers, copies, name),
    };
    let emptied = match phase.sink {
        Sink::File if !emptied(pid, context.grace) => Err(refuse(format!(
            "the {name} phase's process group {pid} outlived its SIGKILL"
        ))),
        _ => Ok(()),
    };
    let synced = kept
        .iter()
        .try_for_each(File::sync_all)
        .map_err(|error| refuse(format!("the {name} phase's streams: {error}")));
    let ended = streams.and(emptied).and(synced);
    let recorded = if ended.is_ok() {
        status
    } else {
        Status::Failed
    };
    write(&file(dir, name, "status"), &recorded.line())?;
    ended.map(|()| status)
}

/// On each poll, `emptied` reaps the phase's child where it has exited and awaits reaping, then
/// treats the group as empty once `kill(-group, 0)` finds no member or each member `/proc`
/// lists is a zombie.
fn emptied(group: libc::pid_t, grace: u64) -> bool {
    let until = Instant::now() + Duration::from_secs(grace);
    loop {
        let mut status = 0;
        // SAFETY: `status` is a live `c_int`. With `WNOHANG` the call returns at once, and it
        // gives `ECHILD` for a child reaped earlier.
        unsafe { libc::waitpid(group, &mut status, libc::WNOHANG) };
        // SAFETY: Signal 0 makes `kill(-group, 0)` a read-only probe. `ESRCH` means the group is empty.
        let probed = unsafe { libc::kill(-group, 0) };
        if probed == -1 && io::Error::last_os_error().raw_os_error() == Some(libc::ESRCH) {
            return true;
        }
        if zombies(group) == Some(true) {
            return true;
        }
        if Instant::now() >= until {
            return false;
        }
        thread::sleep(POLL);
    }
}

/// `zombies` reads `/proc/<pid>/stat` of each listed process. It gives `Some(true)` when each
/// listed member of `group` is a zombie, and `None` when the listing or a member's line is
/// unreadable.
fn zombies(group: libc::pid_t) -> Option<bool> {
    let mut only = true;
    for entry in std::fs::read_dir("/proc").ok()? {
        let entry = entry.ok()?;
        let named = entry.file_name();
        let Some(pid) = named
            .to_str()
            .filter(|pid| pid.bytes().all(|b| b.is_ascii_digit()))
        else {
            continue;
        };
        let line = match std::fs::read_to_string(format!("/proc/{pid}/stat")) {
            Ok(line) => line,
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(error) if error.raw_os_error() == Some(libc::ESRCH) => continue,
            Err(_) => return None,
        };
        let (_, fields) = line.rsplit_once(") ")?;
        let mut fields = fields.split(' ');
        let (state, _, pgrp) = (fields.next()?, fields.next()?, fields.next()?);
        if pgrp.parse::<libc::pid_t>().ok()? == group {
            only &= ["Z", "X"].contains(&state);
        }
    }
    Some(only)
}

fn joined(
    readers: Vec<thread::JoinHandle<()>>,
    copies: Vec<io::Result<()>>,
    name: &str,
) -> Judged<()> {
    for reader in readers {
        let joined = reader.join();
        joined.map_err(|_| refuse(format!("the {name} phase's stream copy panicked")))?;
    }
    let copied: io::Result<()> = copies.into_iter().collect();
    copied.map_err(|error| refuse(format!("the {name} phase's streams: {error}")))
}

fn watch(
    pid: libc::pid_t,
    seconds: u64,
    context: &Context,
    ended: &mpsc::Receiver<io::Result<()>>,
    streams: usize,
) -> Judged<(Status, Vec<io::Result<()>>)> {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    let grace = Duration::from_secs(context.grace);
    let mut observed = None;
    let mut sent: Option<(i32, Instant)> = None;
    let mut killed: Option<Instant> = None;
    let mut copies = Vec::new();
    loop {
        if observed.is_none() {
            observed = exited(pid).map_err(|error| {
                if error.raw_os_error() != Some(libc::ECHILD) {
                    signal_group(pid, libc::SIGKILL);
                }
                refuse(format!("waiting for process {pid}: {error}"))
            })?;
        }
        copies.extend(ended.try_iter());
        if observed.is_some() && copies.len() == streams {
            break;
        }
        let now = Instant::now();
        if sent.is_none() {
            let signal = context.stop.load(Ordering::SeqCst);
            let code = match signal {
                0 if now >= deadline => Some(124),
                0 => None,
                signal => Some(128 + signal),
            };
            if let Some(code) = code {
                signal_group(pid, libc::SIGTERM);
                sent = Some((code, now));
            }
        }
        match (sent, killed) {
            (Some((_, at)), None) if now >= at + grace => {
                signal_group(pid, libc::SIGKILL);
                killed = Some(now);
            }
            (_, Some(at)) if now >= at + grace => break,
            _ => {}
        }
        thread::sleep(POLL);
    }
    signal_group(pid, libc::SIGKILL);
    if observed.is_none() {
        observed =
            exited(pid).map_err(|error| refuse(format!("waiting for process {pid}: {error}")))?;
    }
    if observed.is_some() {
        reap(pid);
    }
    let status = match (sent, observed) {
        (Some((code, _)), _) => Status::Sent(code),
        (None, Some(status)) => status,
        (None, None) => return Err(refuse(format!("process {pid} outlived its SIGKILL"))),
    };
    Ok((status, copies))
}

#[cfg(test)]
#[path = "phase_tests.rs"]
pub(crate) mod tests;
