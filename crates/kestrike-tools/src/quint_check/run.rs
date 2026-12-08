use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions, Permissions};
use std::io::{self, Read, Write};
use std::net::{TcpListener, UdpSocket};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Component, Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use super::{Case, Command, End, Expected, LoadedCases, Refused, SessionModel, judge};
use crate::environ::{self, Environ};
use crate::json::{Integer, Object, Value};
use crate::process::{self, GroupStop, GroupStopped, Interrupt, Leader, POLL};
use crate::python;
use crate::shell;
use crate::test_run::{Stop, start_opened};
use crate::text::{Text, newlines};

#[cfg(test)]
#[path = "run_tests.rs"]
mod tests;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Bounded {
    /// The leader's status as `python::returncode` gives it.
    Exited(i32),
    /// The caller reads this end as the status 124.
    Expired,
    /// The recorded signal's number, to which the caller adds 128.
    Signalled(i32),
}

/// When `run_bounded` reads `Leader::Exited` with `interrupt` clear, it reaps the leader and
/// returns `Bounded::Exited`. If the leader still runs at the read behind the cutoff or `interrupt`
/// holds a signal, `run_bounded` stops the group with `grace` through [`process::stop_group`]. If
/// `interrupt` already holds a signal at entry, `run_bounded` returns `Bounded::Signalled` before
/// starting a child.
///
/// # Errors
///
/// `run_bounded` returns a sentence if the start fails or is refused, the leader's state check
/// fails, the stop fails, or the leader was reaped elsewhere or outlived the stop.
pub(crate) fn run_bounded(
    argv: &[OsString],
    cwd: &Path,
    environ: &Environ,
    log: &File,
    deadline: Duration,
    grace: Duration,
    interrupt: &Interrupt,
) -> Result<Bounded, String> {
    bounded(
        argv,
        cwd,
        environ,
        log,
        (deadline, grace),
        interrupt,
        &mut |_| (),
    )
}

/// `bounded` is [`run_bounded`] with `started(&child)` called directly behind the spawn's return,
/// ahead of the clock's reading.
fn bounded(
    argv: &[OsString],
    cwd: &Path,
    environ: &Environ,
    log: &File,
    (deadline, grace): (Duration, Duration),
    interrupt: &Interrupt,
    started: &mut dyn FnMut(&Child),
) -> Result<Bounded, String> {
    if let Some(signal) = interrupt.recorded() {
        return Ok(Bounded::Signalled(signal));
    }
    let program = argv.first().map_or_else(OsString::new, Clone::clone);
    let unstarted = |error: &dyn std::fmt::Display| {
        format!(
            "{} cannot be started: {error}",
            Path::new(&program).display()
        )
    };
    let streams = log.try_clone().and_then(|out| Ok((out, log.try_clone()?)));
    let (out, err) = streams.map_err(|error| unstarted(&error))?;
    let mut child = match start_opened(argv, out, err, Some(cwd), environ) {
        Ok(Ok(child)) => child,
        Ok(Err(error)) => return Err(unstarted(&error)),
        Err(Stop::Fault(reason) | Stop::Refused { reason, .. }) => return Err(unstarted(&reason)),
    };
    started(&child);
    let cutoff = Instant::now().checked_add(deadline);
    let ended = || interrupt.recorded().is_some();
    let mut waited = process::leader_left_by(child.id(), cutoff, POLL, &ended);
    // The wait's last read can precede the cutoff, so expiry rests on one more read behind it.
    if matches!(waited, Ok(Leader::Running)) && !ended() {
        waited = process::leader(child.id());
    }
    let signal = interrupt.recorded();
    if matches!(waited, Ok(Leader::Exited)) && signal.is_none() {
        let status = child.wait().map_err(|error| reaped(&program, &error))?;
        return Ok(Bounded::Exited(python::returncode(status)));
    }
    let stopped = stopped(&mut child, grace);
    concluded(&program, waited, stopped, interrupt.recorded())
}

fn reaped(program: &OsStr, error: &io::Error) -> String {
    format!(
        "the leader {} cannot be reaped: {error}",
        Path::new(program).display()
    )
}

fn stopped(child: &mut Child, grace: Duration) -> io::Result<GroupStopped> {
    process::stop_group(child, &GroupStop::new(grace, None, None, POLL))
}

/// `concluded` gives the first that applies: a fault of the stop, a failed read of the leader's
/// state, a recorded signal, the deadline, then the status of the stop's reap.
fn concluded(
    program: &OsStr,
    waited: io::Result<Leader>,
    stopped: io::Result<GroupStopped>,
    signal: Option<i32>,
) -> Result<Bounded, String> {
    let name = Path::new(program).display();
    let status = match stopped {
        Ok(GroupStopped::Reaped(status)) => status,
        Ok(GroupStopped::ReapedElsewhere) => {
            return Err(format!("another waiter reaped the leader {name}"));
        }
        Ok(GroupStopped::Running) => return Err(format!("the leader {name} outlived its stop")),
        Err(error) => return Err(format!("the group of {name} cannot be stopped: {error}")),
    };
    let state = waited
        .map_err(|error| format!("the state of the leader {name} cannot be read: {error}"))?;
    if let Some(signal) = signal {
        return Ok(Bounded::Signalled(signal));
    }
    if state == Leader::Running {
        return Ok(Bounded::Expired);
    }
    Ok(Bounded::Exited(python::returncode(status)))
}

fn quoted(quint: &OsStr) -> OsString {
    let word = Text::from_os(quint);
    shell::join([&word])
        .to_os()
        .expect("a word read from bytes writes back to bytes")
}

/// `session_shim` returns a shell script that invokes `quint` with all arguments, appending
/// `--backend typescript` when the first argument is `run`.
pub(crate) fn session_shim(quint: &OsStr) -> OsString {
    let quoted = quoted(quint);
    let mut shim = OsString::from("#!/bin/sh\nif [ \"$1\" = run ]; then exec ");
    shim.push(&quoted);
    shim.push(" \"$@\" --backend typescript; fi\nexec ");
    shim.push(&quoted);
    shim.push(" \"$@\"\n");
    shim
}

pub(crate) fn family_shim(quint: &OsStr) -> OsString {
    let mut shim = OsString::from("#!/bin/sh\nexec ");
    shim.push(quoted(quint));
    shim.push(" \"$@\"\n");
    shim
}

/// `free_port` releases its TCP listener before it returns, so another process can bind the
/// port before the caller does.
pub(crate) fn free_port() -> io::Result<u16> {
    Ok(TcpListener::bind(("127.0.0.1", 0))?.local_addr()?.port())
}

/// The returned UDP socket holds the claim on the number until the caller drops it.
///
/// # Errors
///
/// A draw fails, or the bind fails with an error other than `AddrInUse`.
pub(crate) fn claim_port() -> io::Result<(u16, UdpSocket)> {
    claim_drawn(&mut free_port)
}

fn claim_drawn(draw: &mut dyn FnMut() -> io::Result<u16>) -> io::Result<(u16, UdpSocket)> {
    loop {
        let port = draw()?;
        match UdpSocket::bind(("127.0.0.1", port)) {
            Ok(claim) => return Ok((port, claim)),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }
    }
}

/// The seconds of a case that declares no deadline, or a deadline of 0.
pub(crate) const CASE_SECONDS: u64 = 1100;
/// The grace between the stop's SIGTERM and its closing SIGKILL.
pub(crate) const KILL_GRACE: Duration = Duration::from_secs(10);
const WORKING_LOG_BOUND: u64 = 256 << 20;
const WORKING_INPUT_BOUND: u64 = 64 << 20;
const SHIM_MODE: u32 = 0o755;

pub(crate) struct Runner<'a> {
    pub(crate) environ: &'a Environ,
    pub(crate) interrupt: &'a Interrupt,
    pub(crate) seconds: u64,
    pub(crate) grace: Duration,
}

/// `run_case` makes `<output>/<name>`, writes the case's input texts and `tlc.json` into it, runs
/// the case's command under [`run_bounded`] with `quint.log` as both streams and writes
/// `RUN  <name>` to `out`. Incomplete cases return `End::Incomplete` before `PASS`. After writing
/// `PASS <name> (<seconds>s)`, `run_case` returns `End::Passed` if record construction succeeds or
/// `End::Failed` if it fails. A signal leaves the directory and the log as the stop left them.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_case(
    runner: &Runner<'_>,
    loaded: &LoadedCases<'_>,
    case: &Case,
    source: &Path,
    output: &Path,
    quint: &OsStr,
    workers: &Integer,
    out: &mut dyn Write,
) -> End {
    let made = Made {
        runner,
        loaded,
        case,
        name: &case.fields().name,
    };
    made.run(source, output, quint, workers, out)
        .unwrap_or_else(End::Failed)
}

struct Made<'a> {
    runner: &'a Runner<'a>,
    loaded: &'a LoadedCases<'a>,
    case: &'a Case,
    name: &'a str,
}

impl Made<'_> {
    fn failed(&self, path: &Path, error: &dyn std::fmt::Display) -> String {
        format!("{}: {}: {error}", self.name, path.display())
    }

    fn said(&self, out: &mut dyn Write, line: &str) -> Result<(), String> {
        out.write_all(line.as_bytes())
            .and_then(|()| out.flush())
            .map_err(|error| format!("{}: standard output: {error}", self.name))
    }

    fn run(
        &self,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
        out: &mut dyn Write,
    ) -> Result<End, String> {
        let (name, dispatch) = (self.name, self.loaded.dispatch());
        let directory = output.join(name);
        fs::create_dir(&directory).map_err(|error| self.failed(&directory, &error))?;
        let texts = dispatch
            .inputs(self.case, source)
            .map_err(|r| r.to_string())?;
        let mut paths = Vec::with_capacity(texts.len());
        for (file, text) in &texts {
            let path = within(&directory, file)
                .ok_or_else(|| format!("{name}: the input name {file:?} is no file name"))?;
            created(&path, text.as_bytes(), None).map_err(|error| self.failed(&path, &error))?;
            paths.push((file, path));
        }
        let settings = directory.join("tlc.json");
        let workers_text = format!("{{\"workers\": {workers}}}\n");
        created(&settings, workers_text.as_bytes(), None)
            .map_err(|error| self.failed(&settings, &error))?;
        let tlc = self.case.fields().command == Command::Tlc;
        let (port, claim) = if tlc {
            let (port, claim) =
                claim_port().map_err(|error| format!("{name}: no port can be claimed: {error}"))?;
            (Some(port), Some(claim))
        } else {
            (None, None)
        };
        let argv = self.loaded.command(self.case, quint, &directory, port);
        let argv = argv.map_err(|refusal| refusal.to_string())?;
        let (environ, cwd) = self.start(source, quint, &directory)?;
        let started = Instant::now();
        self.said(out, &format!("RUN  {name}\n"))?;
        let log_path = directory.join("quint.log");
        let log = OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .custom_flags(libc::O_NOFOLLOW)
            .open(&log_path)
            .map_err(|error| self.failed(&log_path, &error))?;
        let limits = (deadline(self.case, self.runner.seconds), self.runner.grace);
        let interrupt = self.runner.interrupt;
        let ended = run_bounded(&argv, &cwd, &environ, &log, limits.0, limits.1, interrupt);
        let closed = crate::fixtures::close(log);
        drop(claim);
        let status = match ended.map_err(|sentence| format!("{name}: {sentence}"))? {
            Bounded::Signalled(signal) => {
                let code = u8::try_from(128 + signal).unwrap_or(u8::MAX);
                return Ok(End::Stopped(code));
            }
            Bounded::Expired => 124,
            Bounded::Exited(status) => status,
        };
        closed.map_err(|error| self.failed(&log_path, &error))?;
        self.cleared(&directory.join("_apalache-out"))?;
        if status < 0 || [124, 130, 137, 143].contains(&status) {
            return Ok(End::Incomplete(format!(
                "{name}: incomplete command exit {status}"
            )));
        }
        let read = bounded_read(&log_path, WORKING_LOG_BOUND)
            .map_err(|error| self.failed(&log_path, &error))?;
        let log = String::from_utf8(read).map_err(|e| self.failed(&log_path, &e))?;
        let model = self.loaded.model("session").unwrap_or_default();
        let session = SessionModel::new(model).map_err(|refusal| refusal.to_string())?;
        let returncode = Value::Integer(Integer::from(u64::from(status.unsigned_abs())));
        let facts = match judge(dispatch, self.case, &newlines(log), &returncode, &session) {
            Ok(facts) => facts,
            Err(Refused::Incomplete(sentence)) => return Ok(End::Incomplete(sentence)),
            Err(Refused::Mismatch(s) | Refused::Value(s) | Refused::Key(s)) => return Err(s),
        };
        let seconds = python::round(&Value::Float(started.elapsed().as_secs_f64()), 2);
        let seconds = seconds.expect("a float rounds to a float");
        let Value::Float(shown) = seconds else {
            unreachable!("a float rounds to a float")
        };
        let shown = python::repr_float(shown);
        self.said(out, &format!("PASS {name} ({shown}s)\n"))?;
        let mut result = Object::new();
        result.insert("case", Value::String(Text::from(name)));
        let words = argv
            .iter()
            .skip(1)
            .map(|word| Value::String(Text::from_os(word)));
        result.insert("command", Value::Array(words.collect()));
        let expected = match self.case.fields().expected {
            Expected::Ok => "ok",
            Expected::Violation => "violation",
        };
        result.insert("expected", Value::String(Text::from(expected)));
        result.insert("returncode", returncode);
        result.insert("seconds", seconds);
        let port = port.map_or(Value::Null, |port| {
            Value::Integer(Integer::from(u64::from(port)))
        });
        result.insert("port", port);
        let constants = dispatch.constants(self.case).map_err(|r| r.to_string())?;
        let mut values = Object::new();
        for (key, value) in constants.entries() {
            values.insert(key.as_str(), Value::String(Text::from(value.as_str())));
        }
        result.insert("constants", Value::Object(values));
        for (key, value) in facts.into_members() {
            result.insert(key, value);
        }
        let mut digests = Object::new();
        for (file, path) in paths {
            let bytes = bounded_read(&path, WORKING_INPUT_BOUND)
                .map_err(|error| self.failed(&path, &error))?;
            let digest = Value::String(Text::from(python::hexdigest(&bytes)));
            digests.insert(file.as_str(), digest);
        }
        result.insert("inputs", Value::Object(digests));
        Ok(End::Passed(Value::Object(result)))
    }

    /// A replay starts in `source.parent().unwrap_or(source)` with `<directory>/bin` ahead of the
    /// runner's `PATH` and `TMPDIR` removed; every other command starts in `directory` with the
    /// runner's environment.
    fn start(
        &self,
        source: &Path,
        quint: &OsStr,
        directory: &Path,
    ) -> Result<(Environ, PathBuf), String> {
        let mut environ = self.runner.environ.clone();
        if self.case.fields().command != Command::Replay {
            return Ok((environ, directory.to_owned()));
        }
        let bin = directory.join("bin");
        fs::create_dir(&bin).map_err(|error| self.failed(&bin, &error))?;
        let session = self.case.fields().family == "session";
        let shim = if session {
            session_shim(quint)
        } else {
            family_shim(quint)
        };
        let path = bin.join("quint");
        created(&path, shim.as_encoded_bytes(), Some(SHIM_MODE))
            .map_err(|error| self.failed(&path, &error))?;
        let Some(old) = environ::get(&environ, "PATH") else {
            return Err(format!("{}: the environment holds no PATH", self.name));
        };
        let mut joined = bin.into_os_string();
        joined.push(":");
        joined.push(old);
        environ::set(&mut environ, "PATH", joined);
        environ::remove(&mut environ, "TMPDIR");
        Ok((environ, source.parent().unwrap_or(source).to_owned()))
    }

    fn cleared(&self, path: &Path) -> Result<(), String> {
        match fs::symlink_metadata(path) {
            Ok(status) if status.file_type().is_symlink() => {
                Err(self.failed(path, &"a link stands at the name"))
            }
            Ok(status) if status.is_dir() => {
                fs::remove_dir_all(path).map_err(|error| self.failed(path, &error))
            }
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(self.failed(path, &error)),
            Ok(_) | Err(_) => Ok(()),
        }
    }
}

/// `deadline` reads a deadline below 0 as zero seconds and an unset or zero one as `seconds`.
fn deadline(case: &Case, seconds: u64) -> Duration {
    let zero = Integer::from(0u64);
    match &case.fields().deadline {
        Some(declared) if *declared < zero => Duration::ZERO,
        Some(declared) if *declared > zero => {
            Duration::from_secs(declared.to_string().parse().unwrap_or(u64::MAX))
        }
        _ => Duration::from_secs(seconds),
    }
}

fn within(directory: &Path, name: &str) -> Option<PathBuf> {
    let mut parts = Path::new(name).components();
    let plain = matches!(parts.next(), Some(Component::Normal(_))) && parts.next().is_none();
    (plain && !name.contains('/')).then(|| directory.join(name))
}

fn created(path: &Path, bytes: &[u8], mode: Option<u32>) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    if let Some(mode) = mode {
        file.set_permissions(Permissions::from_mode(mode))?;
    }
    let wrote = file.write_all(bytes);
    wrote.and(crate::fixtures::close(file))
}

/// `bounded_read` opens `path` once, rejects a symlink at its name, and reads up to `bound + 1`
/// bytes of the regular file it opened, refusing a file of more than `bound`.
fn bounded_read(path: &Path, bound: u64) -> io::Result<Vec<u8>> {
    let file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK)
        .open(path)?;
    let status = file.metadata()?;
    let over = || io::Error::other(format!("the file holds more than {bound} bytes"));
    if !status.is_file() {
        return Err(io::Error::other("the entry is no regular file"));
    }
    if status.len() > bound {
        return Err(over());
    }
    let mut bytes = Vec::new();
    (&file).take(bound + 1).read_to_end(&mut bytes)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > bound {
        return Err(over());
    }
    crate::fixtures::close(file)?;
    Ok(bytes)
}
