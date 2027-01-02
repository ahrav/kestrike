//! One request per controller session. The caller reserves the child's wait status until cleanup.
//!
//! If the answer window expires, [`ask_marked`] sends SIGKILL to the controller's process group,
//! waits [`REAP`] for the controller's pipes to close and for its reap, and writes the marker
//! `controller-<episode>-<pgid>.json` with a null `pgid` in the custody directory, whatever the
//! pipes and the reap show. A process that left the controller's session and closed its ends of
//! the pipes stays outside both readings, so the marker holds the host until an operator removes
//! it. Only a timeout triggers the marker write.

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs::{self, File};
use std::io::{self, Read};
use std::os::fd::{AsFd, AsRawFd, BorrowedFd};
use std::os::unix::fs::MetadataExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::held::{Held, held};
use crate::hardware_host::{
    CustodyError, Leader, holds_memory, is_pid_name, pid, send, stat_fields, write_custody_marker,
};
use crate::json::{self, Integer, Object, Value};
use crate::process::{self, Environment};
use crate::python::{repr_float, str_of};
use crate::shell;
use crate::text::{Text, text};

const REAP: Duration = Duration::from_secs(10);
const PIPE_READ_BYTES: usize = 32_768;

/// `closing` holds `true` once the lane began to close the case. A request given the gate reads
/// `closing` and starts its controller while it holds the lock, so a close that takes the lock
/// to set `closing` waits for that start.
#[derive(Debug, Default)]
pub(super) struct Gate {
    pub(super) closing: Mutex<bool>,
}

impl Gate {
    /// A close that sets `closing` under the lock follows the whole of `start` or precedes the
    /// read of `closing`.
    fn admit<T>(&self, start: impl FnOnce() -> T) -> Option<T> {
        let closing = self.closing.lock().unwrap_or_else(PoisonError::into_inner);
        (!*closing).then(start)
    }
}

/// `Marks` holds the resolved custody directory, the boot identity's path and the lane's
/// episode, profile and role, which [`mark_host`] writes into the marker of a silent controller.
#[derive(Clone, Debug)]
pub(super) struct Marks {
    pub(super) directory: PathBuf,
    pub(super) boot: PathBuf,
    pub(super) episode: Text,
    pub(super) profile: Text,
    pub(super) role: Text,
}

/// `custody` is the line the role prints for the host that a marker of [`mark_host`] holds, a
/// silent controller's, and `failure` holds the role's error if
/// the marker write fails.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Left {
    pub(super) custody: Text,
    pub(super) failure: Option<Text>,
}

/// `code` is the controller's exit status and `out` its standard output, or `code` is `None` and
/// `out` explains why the request yielded no answer. `left` holds custody details when the
/// response window expires.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Asked {
    pub(super) code: Option<i32>,
    pub(super) out: String,
    pub(super) left: Option<Left>,
}

pub(super) fn ask_marked(
    controller: Text,
    seconds: f64,
    verb: Text,
    request: Object,
    marks: &Marks,
    gate: Option<&Gate>,
) -> Asked {
    let reading = Reading {
        table: Path::new("/proc"),
        reap: REAP,
    };
    ask_over(&reading, controller, seconds, verb, request, marks, gate)
}

/// [`ask_over`] uses `table` to identify pipe holders and read the controller's start time, and
/// waits `reap` for a killed controller's pipes and its reap.
#[derive(Clone, Copy, Debug)]
pub(super) struct Reading<'a> {
    pub(super) table: &'a Path,
    pub(super) reap: Duration,
}

/// `ask_over` runs the controller as [`ask`] does and returns its answer with `left` unset. A
/// request given a `gate` reads `closing` and starts its controller under the gate's lock; where
/// `closing` holds, it starts no controller and returns `not relayed: the lane had begun to
/// close the case`.
///
/// If the window expires, `ask_over` reads what the controller left through [`remains`], writes
/// the marker `controller-<episode>-<pgid>.json` in `marks.directory` and returns an `Asked`
/// whose `code` is `None` and whose `out` contains `no answer within <seconds> s`, that reading
/// and the marker's sentence. The marker holds the request's `case`, the custody line, the
/// processes of the reading by pid with their start times, and a `release` that names the
/// controller's command with `verb`. `left` carries the custody line, and the role's failure if
/// the marker write fails. A controller that has not ended by then stays an unreaped child of
/// this process.
pub(super) fn ask_over(
    reading: &Reading<'_>,
    controller: Text,
    seconds: f64,
    verb: Text,
    request: Object,
    marks: &Marks,
    gate: Option<&Gate>,
) -> Asked {
    let case = request.get("case").cloned().unwrap_or(Value::Null);
    let mut started = match start(&controller, seconds, verb, request, gate) {
        Ok(started) => started,
        Err(out) => {
            return Asked {
                code: None,
                out,
                left: None,
            };
        }
    };
    let (child, begun) = (&mut started.child, started.begun);
    let mut pipes = Pipes::default();
    let answer = pipes.answered(
        child,
        || seconds - begun.elapsed().as_secs_f64(),
        held,
        std::thread::sleep,
    );
    if !matches!(answer, Ok(None)) {
        let answer =
            answer.map(|ended| ended.map(|code| (code, std::mem::take(&mut pipes.output))));
        let (code, out) = reply(answer, || cleaned(child), seconds);
        return Asked {
            code,
            out,
            left: None,
        };
    }
    let group = child.id();
    let observed = held(group);
    let remains = remains(child, &mut pipes, observed, kill_controller, reading);
    let (marked, left) = leave(marks, &case, group, &remains, &started.command);
    let mut read = remains.left;
    if remains.open {
        let written = Text::from(String::from_utf8_lossy(&pipes.output).into_owned());
        read.push_str(&format!("; it had written {}", written.repr()));
    }
    Asked {
        code: None,
        out: format!(
            "no answer within {} s; {read}; {marked}",
            repr_float(seconds)
        ),
        left: Some(left),
    }
}

struct Started {
    child: Child,
    begun: Instant,
    command: Text,
}

/// `ask` splits `controller` and runs the command in a new session with `verb` and the JSON
/// request as trailing arguments. The caller supplies a request within the JSON nesting limit
/// and reserves the child's wait status until cleanup, including against any-child waits on other
/// threads. SIGCHLD must keep the child waitable throughout the call. A controller that splits
/// to zero words, malformed quoting, an unencodable word or a non-waitable SIGCHLD action
/// gives `unavailable` before spawn.
///
/// The finite, nonnegative window starts after `spawn` returns successfully. A helper can keep a
/// pipe open past the leader's exit. A reply carries the signed status and replacement-decoded
/// stdout; a timeout or failure carries `None` and its reason. A remaining pipe window above
/// `i32::MAX` milliseconds fails after spawn. Loss of the wait status ends ownership immediately.
/// Otherwise cleanup signals the group with the pipe readers open. A successful send allows ten
/// seconds for the reap; a failed send allows one status sample. A cleanup error withholds the reply.
pub fn ask(controller: Text, seconds: f64, verb: Text, request: Object) -> (Option<i32>, String) {
    let mut started = match start(&controller, seconds, verb, request, None) {
        Ok(started) => started,
        Err(reason) => return (None, reason),
    };
    let (child, begun) = (&mut started.child, started.begun);
    let answer = collect(
        child,
        || seconds - begun.elapsed().as_secs_f64(),
        held,
        std::thread::sleep,
    );
    reply(answer, || cleaned(child), seconds)
}

/// `start` checks the window and the command, takes the lock of a given `gate`, and spawns the
/// controller in a new session while it holds that lock. `begun` is the instant the spawn
/// returned, where the window starts.
///
/// # Errors
///
/// `start` returns `unavailable: ` with the reason for a refused window or command and for a
/// failed spawn, and `not relayed: the lane had begun to close the case` where the gate's
/// `closing` holds.
fn start(
    controller: &Text,
    seconds: f64,
    verb: Text,
    request: Object,
    gate: Option<&Gate>,
) -> Result<Started, String> {
    let unavailable = |reason: String| format!("unavailable: {reason}");
    if !seconds.is_finite() || seconds < 0.0 {
        return Err(unavailable(
            "the controller window must be finite and nonnegative".into(),
        ));
    }
    let mut words = match shell::split(controller) {
        Ok(words) => words,
        Err(error) => {
            return Err(unavailable(
                match error {
                    shell::Error::UnclosedQuotation => "No closing quotation",
                    shell::Error::TrailingBackslash => "No escaped character",
                }
                .into(),
            ));
        }
    };
    if words.is_empty() {
        return Err(unavailable("the controller command has no words".into()));
    }
    words.push(verb);
    let Some(argv) = words.iter().map(Text::to_os).collect::<Option<Vec<_>>>() else {
        return Err(unavailable("a controller word cannot be encoded".into()));
    };
    if let Err(reason) = process::refuse_ignored_sigchld() {
        return Err(unavailable(reason));
    }
    let mut command = Command::new(&argv[0]);
    command
        .args(&argv[1..])
        .arg(json::line(&Value::Object(request)))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let handled = process::handled_set();
    // SAFETY: `handled` is initialized before the fork. The hook calls async-signal-safe functions
    // on the child's session and signal state and reads errno if `setsid` fails.
    unsafe {
        command.pre_exec(move || {
            if libc::setsid() < 0 {
                return Err(io::Error::last_os_error());
            }
            process::child_defaults(&handled)?;
            process::file_size_signal_default()
        });
    }
    let mut spawn = || {
        process::exec_last(&mut command, Environment::Inherited)
            .and_then(|()| command.spawn())
            .map(|child| (child, Instant::now()))
    };
    let spawned = match gate {
        Some(gate) => gate
            .admit(spawn)
            .ok_or_else(|| "not relayed: the lane had begun to close the case".to_owned())?,
        None => spawn(),
    };
    let (child, begun) = spawned.map_err(|error| unavailable(error.to_string()))?;
    Ok(Started {
        child,
        begun,
        command: shell::join(&words),
    })
}

fn cleaned(child: &mut Child) -> Result<(), String> {
    let observed = held(child.id());
    cleanup(child, observed, kill_controller, |child, limit| {
        process::exited_within(child, limit, None).map(|status| status.is_some())
    })
}

pub(super) fn reply(
    answer: io::Result<Option<(i32, Vec<u8>)>>,
    clean: impl FnOnce() -> Result<(), String>,
    seconds: f64,
) -> (Option<i32>, String) {
    if let Err(error) = &answer
        && error.raw_os_error() == Some(libc::ECHILD)
    {
        return (None, format!("unavailable: {error}"));
    }
    if let Err(reason) = clean() {
        let details = match &answer {
            Ok(Some(_)) => reason,
            Ok(None) => format!("no answer within {} s; {reason}", repr_float(seconds)),
            Err(error) => format!("{error}; {reason}"),
        };
        return (None, format!("unavailable: {details}"));
    }
    match answer {
        Ok(Some((status, bytes))) => (
            Some(status),
            String::from_utf8(bytes)
                .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()),
        ),
        Ok(None) => (None, format!("no answer within {} s", repr_float(seconds))),
        Err(error) => (None, format!("unavailable: {error}")),
    }
}

pub(super) fn kill_controller(child: &Child) -> Result<(), String> {
    Leader::new(child)
        .and_then(|leader| send(&leader, libc::SIGKILL))
        .map_err(|error| match error {
            crate::hardware_host::StopError::Signal(_, cause) => {
                format!("SIGKILL to the controller's process group failed: {cause}")
            }
            other => other.to_string(),
        })
}

pub(super) fn cleanup(
    child: &mut Child,
    observed: io::Result<Held>,
    stop: impl FnOnce(&Child) -> Result<(), String>,
    wait: impl FnOnce(&mut Child, Duration) -> io::Result<bool>,
) -> Result<(), String> {
    if matches!(observed, Ok(Held::Gone)) {
        return Err(io::Error::from_raw_os_error(libc::ECHILD).to_string());
    }
    let mut errors = Vec::new();
    if let Err(error) = observed {
        errors.push(error.to_string());
    }
    let limit = match stop(child) {
        Ok(()) => REAP,
        Err(reason) => {
            errors.push(reason);
            Duration::ZERO
        }
    };
    match wait(child, limit) {
        Ok(true) => {}
        Ok(false) if limit == REAP => errors.push(format!(
            "controller {} still runs after SIGKILL",
            child.id()
        )),
        Ok(false) => errors.push(format!("controller {} is still unreaped", child.id())),
        Err(error) => errors.push(format!("wait: {error}")),
    }
    if errors.is_empty() {
        Ok(())
    } else {
        Err(errors.join("; "))
    }
}

/// `ended` marks the pipes that reached their end, standard output first, and `output` holds
/// the bytes read from standard output.
#[derive(Debug, Default)]
pub(super) struct Pipes {
    ended: [bool; 2],
    output: Vec<u8>,
}

impl Pipes {
    /// `drain` reads both pipes until each reached EOF, which gives `true`, or until `left`
    /// turns negative, which gives `false`. A later call continues with the pipes that stay
    /// open.
    fn drain(&mut self, child: &mut Child, left: &impl Fn() -> f64) -> io::Result<bool> {
        let stdout = child.stdout.as_mut().expect("controller stdout was piped");
        let stderr = child.stderr.as_mut().expect("controller stderr was piped");
        let mut fds = [stdout.as_raw_fd(), stderr.as_raw_fd()].map(|fd| libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        });
        for (fd, ended) in fds.iter_mut().zip(self.ended) {
            if ended {
                fd.fd = -1;
            }
        }
        let mut buf = [0; PIPE_READ_BYTES];
        while fds.iter().any(|fd| fd.fd >= 0) {
            let remaining = left();
            if remaining < 0.0 {
                return Ok(false);
            }
            let millis = poll_millis(remaining)?;
            // SAFETY: both poll entries are initialized and writable until the call returns.
            if unsafe { libc::poll(fds.as_mut_ptr(), 2, millis) } < 0 {
                let error = io::Error::last_os_error();
                if error.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(error);
            }
            if left() < 0.0 {
                return Ok(false);
            }
            for (index, fd) in fds.iter_mut().enumerate() {
                if fd.revents == 0 {
                    continue;
                }
                let read = if index == 0 {
                    stdout.read(&mut buf)
                } else {
                    stderr.read(&mut buf)
                };
                match read {
                    Ok(0) => {
                        fd.fd = -1;
                        self.ended[index] = true;
                    }
                    Ok(n) if index == 0 => self.output.extend_from_slice(&buf[..n]),
                    Ok(_) => {}
                    Err(error) if error.kind() == io::ErrorKind::Interrupted => {}
                    Err(error) => return Err(error),
                }
            }
        }
        Ok(true)
    }

    /// `answered` drains the pipes and then samples `status`, pausing up to 50 ms between
    /// samples. `Held::Ended(code)` yields `Some(code)`. A drain timeout or a nonpositive
    /// `left()` after `Held::Running` yields `None`.
    fn answered(
        &mut self,
        child: &mut Child,
        left: impl Fn() -> f64,
        mut status: impl FnMut(u32) -> io::Result<Held>,
        pause: impl Fn(Duration),
    ) -> io::Result<Option<i32>> {
        if !self.drain(child, &left)? {
            return Ok(None);
        }
        let mut interval = 0.001_f64;
        loop {
            match status(child.id())? {
                Held::Ended(code) => return Ok(Some(code)),
                Held::Gone => return Err(io::Error::from_raw_os_error(libc::ECHILD)),
                Held::Running => {}
            }
            let remaining = left();
            if remaining <= 0.0 {
                return Ok(None);
            }
            pause(Duration::from_secs_f64(remaining.min(interval)));
            interval = (interval * 2.0).min(0.05);
        }
    }
}

pub(super) fn collect(
    child: &mut Child,
    left: impl Fn() -> f64,
    status: impl FnMut(u32) -> io::Result<Held>,
    pause: impl Fn(Duration),
) -> io::Result<Option<(i32, Vec<u8>)>> {
    let mut pipes = Pipes::default();
    let ended = pipes.answered(child, left, status, pause)?;
    Ok(ended.map(|code| (code, pipes.output)))
}

pub(super) fn poll_millis(left: f64) -> io::Result<i32> {
    let millis = (left * 1000.0).ceil();
    if millis > f64::from(i32::MAX) {
        Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "the controller window exceeds the poll limit",
        ))
    } else {
        Ok(millis as i32)
    }
}

/// `left` summarizes the controller group's state after the wait. `processes` maps each observed
/// pid to its start time, and `open` tells whether a pipe was open at the end of the wait.
#[derive(Debug, PartialEq)]
pub(super) struct Remains {
    pub(super) left: String,
    pub(super) processes: BTreeMap<Integer, Integer>,
    pub(super) open: bool,
}

/// `remains` calls `stop` unless `observed` is [`Held::Gone`], and after a successful `stop`
/// allows up to `reading.reap` in total for both pipes to reach EOF and for the subsequent wait
/// for the controller's exit, which it reaps. Before it closes the pipes, it reads each process
/// that holds an open one from `reading.table`, and it reads the start time of a controller
/// that has not ended. `left` says whether both pipes reached EOF and the controller's exit was
/// observed, including by the final `try_wait`, or identifies what remained: an unended
/// controller, open pipes and their holders. A lost wait status, a failed `stop`, a failed wait
/// and a failed read of the pipes or the table give a `left` that names the failure.
pub(super) fn remains(
    child: &mut Child,
    pipes: &mut Pipes,
    observed: io::Result<Held>,
    stop: impl FnOnce(&Child) -> Result<(), String>,
    reading: &Reading<'_>,
) -> Remains {
    let table = reading.table;
    let group = child.id();
    let mut faults = Vec::new();
    let mut ended = None;
    let mut reserved = !matches!(observed, Ok(Held::Gone));
    if reserved {
        if let Err(error) = observed {
            faults.push(format!("the controller's state cannot be read: {error}"));
        }
        let bound = match stop(child) {
            Ok(()) => reading.reap.as_secs_f64(),
            Err(reason) => {
                faults.push(reason);
                0.0
            }
        };
        let sent = Instant::now();
        let left = || bound - sent.elapsed().as_secs_f64();
        let waited = match pipes.drain(child, &left) {
            Ok(true) => {
                process::exited_within(child, Duration::from_secs_f64(left().max(0.0)), None)
            }
            Ok(false) => Ok(None),
            Err(error) => {
                faults.push(format!("the controller's pipes cannot be read: {error}"));
                Ok(None)
            }
        };
        let sampled = waited.and_then(|status| match status {
            None => child.try_wait(),
            ended => Ok(ended),
        });
        match sampled {
            Ok(status) => ended = status.map(process::exit_code),
            Err(error) => {
                faults.push(format!("wait: {error}"));
                reserved = false;
            }
        }
    } else {
        let lost = io::Error::from_raw_os_error(libc::ECHILD);
        faults.push(format!("the controller's wait status was lost: {lost}"));
    }
    let open = pipes.ended != [true, true];
    let mut names = Vec::new();
    let ends = [
        child.stdout.as_ref().map(AsFd::as_fd),
        child.stderr.as_ref().map(AsFd::as_fd),
    ];
    for (end, ended) in ends.into_iter().zip(pipes.ended) {
        if let (Some(end), false) = (end, ended) {
            match pipe_name(end) {
                Ok(name) => names.push(name),
                Err(error) => faults.push(format!("a pipe's status cannot be read: {error}")),
            }
        }
    }
    let holders = if open {
        pipe_holders(table, &names).unwrap_or_else(|error| {
            faults.push(error.to_string());
            BTreeMap::new()
        })
    } else {
        BTreeMap::new()
    };
    drop((child.stdout.take(), child.stderr.take()));
    let mut processes: BTreeMap<Integer, Integer> = holders
        .iter()
        .map(|(pid, (started, _))| (pid.clone(), started.clone()))
        .collect();
    if ended.is_none() && reserved {
        match stat_fields(&table.join(group.to_string()).join("stat")) {
            Ok(Some(fields)) if fields.len() >= 20 => match number(&fields[19]) {
                Ok(started) => {
                    processes.insert(Integer::from(u64::from(group)), started);
                }
                Err(error) => faults.push(error.to_string()),
            },
            Ok(_) => {}
            Err(error) => faults.push(error.to_string()),
        }
    }
    let bound = repr_float(reading.reap.as_secs_f64());
    let left = if !faults.is_empty() {
        format!(
            "the lane could not read what its process group {group} left ({}), and the \
             controller or a process it started may still be at work",
            faults.join("; ")
        )
    } else if let (Some(status), false) = (ended, open) {
        format!(
            "within {bound} s of the SIGKILL of its process group {group} the controller had \
             ended with status {status} and its pipes had closed: the lane read no process of \
             it, and one that left its session and released the pipes may still be at work"
        )
    } else {
        let state = ended.map_or_else(
            || "had not ended".to_owned(),
            |status| format!("had ended with status {status}"),
        );
        let what = if open {
            let who: Vec<String> = holders
                .iter()
                .map(|(pid, (_, group))| format!("process {pid} of process group {group}"))
                .collect();
            let who = if who.is_empty() {
                "a process the lane could not name".to_owned()
            } else {
                who.join(" and ")
            };
            format!("its pipes were still open, held by {who}, which may still be at work")
        } else {
            "may still be at work".to_owned()
        };
        format!(
            "{bound} s after the SIGKILL of its process group {group} the controller {state} \
             and {what}"
        )
    };
    Remains {
        left,
        processes,
        open,
    }
}

fn number(field: &Text) -> Result<Integer, CustodyError> {
    crate::args::integer(field).map_err(|_| CustodyError::Number(field.clone()))
}

fn pipe_name(end: BorrowedFd<'_>) -> io::Result<OsString> {
    let inode = File::from(end.try_clone_to_owned()?).metadata()?.ino();
    Ok(OsString::from(format!("pipe:[{inode}]")))
}

/// `pipe_holders` maps the pid of each process other than this one that holds memory and a
/// descriptor of one of `pipes` to its start time and its process group. `pipes` holds the
/// targets `pipe:[<inode>]` that `<table>/<pid>/fd` gives for both ends of a pipe. A process
/// with an unreadable descriptor list or a missing `stat` record contributes no entry.
///
/// # Errors
///
/// `pipe_holders` returns [`CustodyError::Processes`] if it cannot list `table`. It propagates
/// errors from [`pid`] before checking pipe ownership and from [`stat_fields`],
/// [`holds_memory`], and `number` after finding a matching descriptor.
fn pipe_holders(
    table: &Path,
    pipes: &[OsString],
) -> Result<BTreeMap<Integer, (Integer, Integer)>, CustodyError> {
    let own = Integer::from(u64::from(std::process::id()));
    let names = fs::read_dir(table)
        .and_then(|entries| {
            entries
                .map(|entry| entry.map(|entry| entry.file_name()))
                .collect::<io::Result<Vec<_>>>()
        })
        .map_err(CustodyError::Processes)?;
    let mut holders = BTreeMap::new();
    for name in names {
        let text = Text::from_os(&name);
        if !is_pid_name(&text) {
            continue;
        }
        let process = pid(&text)?;
        if process == own {
            continue;
        }
        let entry = table.join(&name);
        let listed = fs::read_dir(entry.join("fd")).and_then(|descriptors| {
            descriptors
                .map(|descriptor| descriptor.map(|descriptor| descriptor.path()))
                .collect::<io::Result<Vec<_>>>()
        });
        let Ok(descriptors) = listed else {
            continue;
        };
        let held = descriptors.iter().any(|descriptor| {
            fs::read_link(descriptor).is_ok_and(|target| pipes.iter().any(|pipe| *pipe == target))
        });
        if !held {
            continue;
        }
        let Some(fields) = stat_fields(&entry.join("stat"))? else {
            continue;
        };
        if fields.len() >= 20 && holds_memory(&entry, &fields)? {
            holders.insert(process, (number(&fields[19])?, number(&fields[2])?));
        }
    }
    Ok(holders)
}

/// `leave` writes the controller's marker through [`mark_host`] and returns its sentence for the
/// answer with the [`Left`] for the lane.
fn leave(
    marks: &Marks,
    case: &Value,
    group: u32,
    remains: &Remains,
    command: &Text,
) -> (String, Left) {
    let custody = text!(
        "unknown: ",
        &remains.left,
        "; the host is left for an operator"
    );
    let name = format!("controller-{}-{group}", marks.episode);
    let mut processes = Object::new();
    for (process, started) in &remains.processes {
        processes.insert(
            Text::from(process.to_string()),
            Value::Integer(started.clone()),
        );
    }
    let release = text!(
        "no process that `",
        command,
        "` started is left on the host"
    );
    mark_host(
        marks,
        &name,
        "controller",
        case,
        custody,
        release,
        Some(processes),
    )
}

/// `mark_host` writes the marker `<name>.json` with a null `pgid`, the lane's episode, profile
/// and role, `case`, `custody`, `release` and, where given, `processes`. Such a marker names no
/// process group and holds the host for the current boot until its file is removed;
/// [`held_custody`](crate::hardware_host::held_custody) prints `release` as the condition of
/// that removal. `mark_host` returns the marker's sentence for an answer with the [`Left`] for
/// the lane. If the write fails, the custody line ends with the instruction to take the host
/// offline and `failure` names the case, the marker by `kind` and the write's error.
pub(super) fn mark_host(
    marks: &Marks,
    name: &str,
    kind: &str,
    case: &Value,
    custody: Text,
    release: Text,
    processes: Option<Object>,
) -> (String, Left) {
    let mut record = Object::new();
    record.insert("pgid", Value::Null);
    record.insert("episode", Value::String(marks.episode.clone()));
    record.insert("profile", Value::String(marks.profile.clone()));
    record.insert("role", Value::String(marks.role.clone()));
    record.insert("case", case.clone());
    // The process that wrote the marker: a sweep's read behind the end of a role takes the
    // file for that role's by it.
    let own = crate::json::Integer::from(u64::from(std::process::id()));
    record.insert("supervisor", Value::Integer(own));
    record.insert("custody", Value::String(custody.clone()));
    record.insert("release", Value::String(release));
    if let Some(processes) = processes {
        record.insert("processes", Value::Object(processes));
    }
    match write_custody_marker(&marks.directory, name, &record, &marks.boot) {
        Ok(()) => (
            format!("the marker {name}.json holds the host for an operator"),
            Left {
                custody,
                failure: None,
            },
        ),
        Err(error) => {
            let marked = text!(
                "its marker could not be written under ",
                &marks.directory,
                " (",
                &error.sentence(),
                "), so take this host offline"
            );
            let failure = text!(
                &str_of(case),
                "'s ",
                kind,
                " marker could not be written under ",
                &marks.directory,
                ": ",
                &error.sentence()
            );
            (
                marked.to_string(),
                Left {
                    custody: text!(custody, "; ", &marked),
                    failure: Some(failure),
                },
            )
        }
    }
}

#[cfg(test)]
#[path = "controller_tests.rs"]
pub(super) mod tests;
