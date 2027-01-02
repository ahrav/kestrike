//! Bounded Quint case execution. The leader's PID identifies the group until the caller reaps it.

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::net::{Ipv4Addr, TcpListener, UdpSocket};
use std::os::fd::AsRawFd;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::Child;
use std::time::{Duration, Instant};

use super::judge::CHANGED;
use super::{Case, Command, Declaration, End, Expected, LoadedCases, Refused, Trace};
use crate::environ::{self, Environ};
use crate::fixtures::close;
use crate::json::{Integer, Object, Value};
use crate::judge_quint::{read_bounded, read_opened};
use crate::process::{self, GroupStop, GroupStopped, Interrupt, Leader, POLL};
use crate::text::{Text, newlines, text};
use crate::tla_check::sole_entry;
use crate::{python, shell, test_run};

#[cfg(test)]
#[path = "run_tests.rs"]
pub(super) mod tests;

pub(crate) const CASE_SECONDS: u64 = 1100;
pub(crate) const KILL_GRACE: Duration = Duration::from_secs(10);
const PORT_DRAWS: usize = 128;
const LOG_NAME: &str = "quint.log";
pub(super) const WORKING_LOG_LIMIT: u64 = 256 * 1024 * 1024;
pub(super) const WORKING_INPUT_LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Bounded {
    Exited(i32),
    Deadline,
    Stopped(i32),
}

#[derive(Debug)]
pub(super) enum ProcessError {
    Refused(test_run::Stop),
    Start(io::Error),
    Wait(io::Error),
    Stop(io::Error),
    ReapedElsewhere,
    StillRunning,
}

impl std::fmt::Display for ProcessError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(error) => write!(f, "the case command was refused: {error}"),
            Self::Start(error) => write!(f, "the case command cannot start: {error}"),
            Self::Wait(error) => write!(f, "the case leader's state cannot be read: {error}"),
            Self::Stop(error) => write!(f, "the case group cannot be stopped: {error}"),
            Self::ReapedElsewhere => f.write_str("another waiter reaped the case leader"),
            Self::StillRunning => f.write_str("the case leader outlived the group stop"),
        }
    }
}

fn case_child(
    argv: &[OsString],
    cwd: &Path,
    environment: &Environ,
    log: &File,
) -> Result<Child, ProcessError> {
    let duplicate = || log.try_clone().map_err(ProcessError::Start);
    test_run::start_with_files(argv, duplicate()?, duplicate()?, Some(cwd), environment)
        .map_err(ProcessError::Refused)?
        .map_err(ProcessError::Start)
}

pub(super) fn bounded(
    interrupt: &Interrupt,
    deadline: Duration,
    grace: Duration,
    start: impl FnOnce() -> Result<Child, ProcessError>,
) -> Result<Bounded, ProcessError> {
    if let Some(signal) = interrupt.recorded() {
        return Ok(Bounded::Stopped(signal));
    }
    if Instant::now().checked_add(deadline).is_none() {
        return Err(ProcessError::Wait(clock_range()));
    }
    let mut child = start()?;
    let cutoff = Instant::now().checked_add(deadline);
    let interrupted = || interrupt.recorded().is_some();
    let waited = match cutoff {
        Some(_) if deadline.is_zero() => Ok(None),
        Some(cutoff) => match process::leader_left_by(child.id(), Some(cutoff), POLL, &interrupted)
        {
            Ok(Leader::Running) if !interrupted() => process::leader(child.id()),
            found => found,
        }
        .map(Some),
        None => Err(clock_range()),
    };
    if matches!(waited, Ok(Some(Leader::Exited))) && !interrupted() {
        let status = child.wait().map_err(ProcessError::Wait)?;
        return Ok(Bounded::Exited(python::returncode(status)));
    }
    if matches!(waited, Ok(Some(Leader::Reaped))) {
        return Err(ProcessError::ReapedElsewhere);
    }
    stop_session(&mut child, grace)?;
    waited.map_err(ProcessError::Wait)?;
    Ok(interrupt
        .recorded()
        .map_or(Bounded::Deadline, Bounded::Stopped))
}

fn clock_range() -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        "the deadline does not fit the monotonic clock",
    )
}

fn case_stop(grace: Duration) -> GroupStop<'static> {
    GroupStop::new(grace, None, Some(KILL_GRACE), POLL).with_leader_kill()
}

fn stop_session(child: &mut Child, grace: Duration) -> Result<(), ProcessError> {
    match process::stop_group(child, &case_stop(grace)).map_err(ProcessError::Stop)? {
        GroupStopped::Reaped(_) => {}
        GroupStopped::ReapedElsewhere => return Err(ProcessError::ReapedElsewhere),
        GroupStopped::Running => return Err(ProcessError::StillRunning),
    }
    Ok(())
}

fn shim(quint: &OsStr, session: bool) -> OsString {
    let word = Text::from_os(quint);
    let quoted = shell::join([&word]);
    let header = "#!/bin/sh\n";
    let script = if session {
        text!(
            header,
            "if [ \"$1\" = run ]; then exec ",
            &quoted,
            " \"$@\" --backend typescript; fi\nexec ",
            &quoted,
            " \"$@\"\n"
        )
    } else {
        text!(header, "exec ", &quoted, " \"$@\"\n")
    };
    script.to_os().expect("shell quoting preserves OS text")
}

pub(super) fn free_port() -> io::Result<u16> {
    TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?
        .local_addr()
        .map(|addr| addr.port())
}

#[derive(Debug)]
pub(super) enum PortClaim {
    Claimed(u16, UdpSocket),
    Stopped(i32),
}

pub(super) fn claim_port(
    draw: impl Fn() -> io::Result<u16>,
    interrupt: &Interrupt,
) -> io::Result<PortClaim> {
    for _ in 0..PORT_DRAWS {
        if let Some(signal) = interrupt.recorded() {
            return Ok(PortClaim::Stopped(signal));
        }
        let port = draw();
        if let Some(signal) = interrupt.recorded() {
            return Ok(PortClaim::Stopped(signal));
        }
        let port = port?;
        let socket = UdpSocket::bind((Ipv4Addr::LOCALHOST, port));
        if let Some(signal) = interrupt.recorded() {
            return Ok(PortClaim::Stopped(signal));
        }
        match socket {
            Ok(socket) => return Ok(PortClaim::Claimed(port, socket)),
            Err(error) if error.kind() == io::ErrorKind::AddrInUse => {}
            Err(error) => return Err(error),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AddrInUse,
        "no loopback port could be claimed",
    ))
}

fn create_log(path: &Path) -> io::Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create_new(true)
        .open(path)
}

fn read_case_log(log: &File, path: &Path) -> Result<Vec<u8>, String> {
    read_case_log_then(log, path, || ())
}

fn read_case_log_then(
    log: &File,
    path: &Path,
    after_identity_check: impl FnOnce(),
) -> Result<Vec<u8>, String> {
    let held = log.metadata().map_err(|error| at(path, error))?;
    let named = path.symlink_metadata().map_err(|error| at(path, error))?;
    if (held.dev(), held.ino()) != (named.dev(), named.ino()) {
        return Err(at(path, "is not the log opened for this case"));
    }
    after_identity_check();
    // Opening through procfs starts a separate file description at offset zero and preserves
    // the offset shared by the case writers.
    let mut reader = File::open(format!("/proc/self/fd/{}", log.as_raw_fd()))
        .map_err(|error| at(path, error))?;
    let bytes = read_opened(&mut reader, Path::new(LOG_NAME), WORKING_LOG_LIMIT);
    close(reader).map_err(|error| at(path, error))?;
    bytes.map_err(|error| at(path, error))
}

fn incomplete(status: i32) -> bool {
    status < 0 || [124, 130, 137, 143].contains(&status)
}

fn stopped(name: &str, signal: i32) -> Result<End, String> {
    signal
        .checked_add(128)
        .and_then(|code| u8::try_from(code).ok())
        .map(End::Stopped)
        .ok_or_else(|| format!("{name}: invalid signal {signal}"))
}

fn deadline(given: Option<&Integer>, default_seconds: u64) -> Result<Duration, String> {
    let zero = Integer::from(0u64);
    let seconds = match given {
        Some(given) if *given < zero => 0,
        Some(given) if *given > zero => given
            .to_string()
            .parse()
            .map_err(|_| "deadline exceeds a duration")?,
        _ => default_seconds,
    };
    Ok(Duration::from_secs(seconds))
}

pub(super) fn plain(name: &str) -> Result<&Path, String> {
    if crate::paths::single(OsStr::new(name)) {
        Ok(Path::new(name))
    } else {
        Err(format!("{name:?} is not a plain file name"))
    }
}

/// The path's field is its `Debug` form between double quotes: each byte of a sequence that is no
/// UTF-8 as `\x` and two hex digits, a line feed as `\n` and a backslash doubled. Two paths that
/// differ give two fields, and the field holds no line feed; `error` stands behind it as it displays.
/// The form is the standard library's, as the toolchain that builds this file writes it. A search of
/// a sentence for a path's own bytes is unreliable where the form escapes a character of the path.
pub(super) fn at(path: &Path, error: impl std::fmt::Display) -> String {
    format!("{path:?}: {error}")
}

pub(super) fn mkdir(path: &Path) -> Result<(), String> {
    fs::DirBuilder::new()
        .mode(0o700)
        .create(path)
        .map_err(|e| at(path, e))
}

pub(super) fn write_new(path: &Path, bytes: &[u8], mode: Option<u32>) -> Result<(), String> {
    let result = (|| {
        let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
        let wrote = file.write_all(bytes).and_then(|()| {
            if let Some(mode) = mode {
                file.set_permissions(fs::Permissions::from_mode(mode))?;
            }
            Ok(())
        });
        close(file).and(wrote)
    })();
    result.map_err(|e| at(path, e))
}

/// The variable that gives the session replay's test its instance. The test in the `kestrike` crate reads the same name.
const REPLAY_SPEC: &str = "KESTRIKE_Q1_REPLAY_SPEC";

/// The variable that names the changed model. The runner sets it for the run of a regeneration's control and takes it out
/// of every other replay's environment. The control's `quint` alone reads it.
const CHANGED_MODEL: &str = "KESTRIKE_CHANGED_MODEL";

/// A replay case's test starts Quint by the bare name `quint`, so `bin` under `directory` holds
/// the shim of the selected binary and stands first on the case's `PATH`. Under a `directory` that [`super::on_path`]
/// refuses, `bin` would be no entry of `PATH`, and the search would miss the shim: it could start a `quint` of a piece
/// of the split entry or of the inherited path, or find none. Such a `directory` is refused ahead of the
/// making of `bin`.
///
/// A control of a regeneration gives its changed model through the same shim. The trace writer copies the checkout's
/// model beside each trace's instance and starts Quint there, and `changed` names that file and declares the traces: the
/// shim puts the copy staged in `directory` over the writer's and then starts the selected binary. It does so where
/// [`CHANGED_MODEL`] names the copy in this very `directory`, the words `run case.qnt` stand ahead and its working
/// directory has a declared trace's name. At a call that lacks one of the three, as one that asks for the version, it
/// starts the selected binary and writes nothing. The runner sets the variable for its control and clears it for every
/// other replay, so a later one that selects this shim as its Quint reads its writer's own copies. The variable marks no
/// live run: a caller who starts the shim by hand with the saved environment, the same words and a directory of such a
/// name turns the copying on as well.
///
/// A trace so made names the digest of the checkout's model, which the writer read, while Quint ran the changed one. In a
/// run that the runner makes, that difference stands in the traces that this case writes, and no committed file is
/// written over. Those traces differ from the committed ones in their states and not in their record. A copy that fails
/// ends the shim at its status, and the writer with it. Behind the copy the shim reports what Quint will read, in the one
/// line that the verdict of the control asks for: the SHA-256 of the file as it lies in the writer's directory, and that
/// directory's name, which is the trace's. Without it the log of an ordinary replay that fails in the same words would
/// read as the control's. The line goes to standard error: the writer leaves it to its child under every style, and so
/// the test and Cargo do to the case's log, while two styles discard Quint's standard output.
///
/// The session replay's test takes its instance from [`REPLAY_SPEC`], set here to the `replay.qnt` staged in
/// `directory` over any inherited value, so both of its batches read that file and the `session.qnt` staged beside it,
/// the two texts whose digests the case's record holds. A direct run of the test with the variable unset reads the
/// checkout's file. One with it set by hand reads the file it names and writes no record. `directory` is absolute: the
/// test's process starts in another directory.
fn replay_environment(
    quint: &OsStr,
    session: bool,
    changed: Option<(&str, &Declaration)>,
    directory: &Path,
    environ: &Environ,
) -> Result<Environ, String> {
    let mut script = shim(quint, session);
    if let Some((model, declared)) = changed {
        let staged = shell::join([&Text::from_os(directory.join(model).as_os_str())]);
        let names: Vec<&str> = declared.traces().iter().map(Trace::name).collect();
        let copy = text!(
            "#!/bin/sh\nif [ \"$",
            CHANGED_MODEL,
            "\" = ",
            &staged,
            " ] && [ \"$1 $2\" = 'run case.qnt' ]; then\n  case ${PWD##*/} in ",
            &*names.join("|"),
            ")\n    cp ",
            &staged,
            " . && ran=$(sha256sum < ",
            model,
            ") || exit\n    echo \"",
            CHANGED,
            "${ran%% *} in ${PWD##*/}\" >&2 ;;\n  esac\nfi\n"
        );
        let copy = copy.to_os().expect("shell quoting preserves OS text");
        script = [copy, script].into_iter().collect();
    }
    let mut environ = first_on_path(directory, "quint", &script, environ)?;
    environ::remove(&mut environ, CHANGED_MODEL);
    if let Some((model, _)) = changed {
        environ::set(&mut environ, CHANGED_MODEL, directory.join(model).into());
    }
    environ::set(&mut environ, "CARGO_TERM_QUIET", "false".into());
    environ::remove(&mut environ, "TMPDIR");
    if session {
        environ::set(
            &mut environ,
            REPLAY_SPEC,
            directory.join("replay.qnt").into(),
        );
    }
    Ok(environ)
}

/// The run's own copy of the TLA+ tools jar that `TLA_TOOLS_JAR` names. The copy holds the bytes whose
/// SHA-256 equals the one that `verification/tlc/expected.json` declares.
pub(super) struct ToolsJar {
    path: PathBuf,
    digest: String,
}

impl ToolsJar {
    /// Writes the copy into the new file `tla2tools.jar` of `output`, a resolved path, at mode 0444. Java takes
    /// the copy's path as one class-path entry, so [`sole_entry`] holds it as it holds the named jar's.
    pub(super) fn copied(top: &Path, environ: &Environ, output: &Path) -> Result<Self, String> {
        let named = crate::tla_check::command::environment_jar(environ)?;
        let held = crate::judge_tlc::held_jar(top, &named);
        let (bytes, digest) = held.map_err(|error| error.to_string())?;
        let path = output.join("tla2tools.jar");
        sole_entry(&path).map_err(|refusal| refusal.to_string())?;
        write_new(&path, &bytes, Some(0o444))?;
        Ok(Self { path, digest })
    }
}

/// The `java` shim prepends `jar` to each `-cp` argument for `tlc2.TLC` invocations.
fn tlc_environment(directory: &Path, jar: &Path, environ: &Environ) -> Result<Environ, String> {
    let jar = shell::join([&Text::from_os(jar.as_os_str())]);
    let script = text!(
        "#!/bin/sh\ncase \" $* \" in *' tlc2.TLC '*) jar=",
        &jar,
        ": ;; *) jar= ;; esac\nlast=\nfor word do\n  shift\n  [ \"$last\" != -cp ] || word=$jar$word\n",
        "  last=$word\n  set -- \"$@\" \"$word\"\ndone\n",
        "PATH=${PATH#*:}\nexport PATH\nexec java \"$@\"\n"
    );
    let script = script.to_os().expect("shell quoting preserves OS text");
    first_on_path(directory, "java", &script, environ)
}

fn first_on_path(
    directory: &Path,
    name: &str,
    script: &OsStr,
    environ: &Environ,
) -> Result<Environ, String> {
    first_on_path_then(directory, name, script, environ, |_| ())
}

/// Writes `script` as the shim `name` of a new directory `bin` under `directory`, and returns
/// `environ` with `bin` first on its `PATH`.
///
/// A search for the bare `name` passes over a candidate that it cannot execute and starts a later
/// one of the inherited path. So a shim that the kernel does not let this process execute is refused
/// ahead of every start of the case, and so is one whose probe the kernel or a sandbox does not
/// answer. The refusal covers the session replay, whose `quint` a dependency starts by the C
/// library's search.
///
/// Two states of a host pass the probe. With no executable `/bin/sh` the shim's start fails for its
/// missing interpreter and the search passes on, and a toolchain proxy can put a directory of its
/// own ahead of `bin` on the path it hands on. No case of this module tells the kernel's answer from
/// a read of the mode bits, since a `noexec` mount alone tells the two apart.
fn first_on_path_then(
    directory: &Path,
    name: &str,
    script: &OsStr,
    environ: &Environ,
    after_write: impl FnOnce(&Path),
) -> Result<Environ, String> {
    super::on_path(directory)?;
    let bin = directory.join("bin");
    mkdir(&bin)?;
    let shim = bin.join(name);
    write_new(&shim, script.as_encoded_bytes(), Some(0o755))?;
    after_write(&shim);
    crate::ownership::execute_access(&shim).map_err(|error| {
        let passed = "cannot be executed, so the search of the case's PATH would pass it over";
        at(&shim, format!("{passed}: {error}"))
    })?;
    let mut path = bin.into_os_string();
    path.push(":");
    path.push(environ::get(environ, "PATH").ok_or("'PATH'")?);
    let mut environ = environ.clone();
    environ::set(&mut environ, "PATH", path);
    Ok(environ)
}

/// Quint hands a case's model to an Apalache server for its translation. The server's parser recurses over the
/// model, and on Java's default stack the deepest models end it in some starts, so its threads get 8 MiB. The word
/// stands ahead of the caller's own `JVM_ARGS`, of which a later `-Xss` counts. Quint drops the status and the text
/// of an answer that failed, so its client writes them into the case's log.
fn server_environment(environ: &mut Environ) {
    let mut words = OsString::from("-Xss8m");
    if let Some(given) = environ::get(environ, "JVM_ARGS") {
        words.push(" ");
        words.push(given);
    }
    environ::set(environ, "JVM_ARGS", words);
    environ::set(environ, "GRPC_NODE_VERBOSITY", "DEBUG".into());
    environ::set(environ, "GRPC_NODE_TRACE", "subchannel_call".into());
}

pub(super) fn clean_apalache(directory: &Path) -> Result<(), String> {
    let path = directory.join("_apalache-out");
    match path.symlink_metadata() {
        Ok(meta) if meta.is_symlink() => Err(at(&path, "is a symbolic link")),
        Ok(meta) if meta.is_dir() => fs::remove_dir_all(&path).map_err(|e| at(&path, e)),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(at(&path, error)),
    }
}

fn line(out: &mut dyn Write, text: std::fmt::Arguments<'_>) -> io::Result<()> {
    writeln!(out, "{text}").and_then(|()| out.flush())
}

enum RunError {
    Case(String),
    Progress(io::Error),
}

impl From<String> for RunError {
    fn from(reason: String) -> Self {
        Self::Case(reason)
    }
}

/// Writes the evidence and progress lines of one case. The caller remains the sole waiter
/// for its child, holds SIGCHLD at default or a handler with SA_NOCLDWAIT clear, and can
/// signal the child and its process group.
pub struct Runner<'a> {
    pub(crate) environ: &'a Environ,
    pub(crate) interrupt: &'a Interrupt,
    out: &'a mut dyn Write,
    jar: Option<&'a ToolsJar>,
    seconds: u64,
    grace: Duration,
    #[cfg(test)]
    child_status: Option<i32>,
    #[cfg(test)]
    start_hook: Option<&'a dyn Fn(&Path)>,
}

impl<'a> Runner<'a> {
    pub fn new(environ: &'a Environ, interrupt: &'a Interrupt, out: &'a mut dyn Write) -> Self {
        Self {
            environ,
            interrupt,
            out,
            jar: None,
            seconds: CASE_SECONDS,
            grace: KILL_GRACE,
            #[cfg(test)]
            child_status: None,
            #[cfg(test)]
            start_hook: None,
        }
    }

    /// A case with a temporal property runs under `jar`, and fails ahead of its start without one.
    pub(super) fn with_jar(mut self, jar: Option<&'a ToolsJar>) -> Self {
        self.jar = jar;
        self
    }

    #[cfg(test)]
    pub(super) fn child_status(&self) -> Option<i32> {
        self.child_status
    }

    #[cfg(test)]
    pub(super) fn with_bounds(mut self, seconds: u64, grace: Duration) -> Self {
        self.seconds = seconds;
        self.grace = grace;
        self
    }

    #[cfg(test)]
    pub(super) fn with_start_hook(mut self, hook: &'a dyn Fn(&Path)) -> Self {
        self.start_hook = Some(hook);
        self
    }

    #[cfg(test)]
    pub fn run_case(
        &mut self,
        loaded: &LoadedCases<'_>,
        case: &Case,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
    ) -> End {
        self.cli_case(loaded, case, source, output, quint, workers)
            .unwrap_or_else(|error| End::Failed(format!("standard output: {error}")))
    }

    pub(super) fn cli_case(
        &mut self,
        loaded: &LoadedCases<'_>,
        case: &Case,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
    ) -> io::Result<End> {
        match self.execute(loaded, case, source, output, quint, workers) {
            Ok(end) => Ok(end),
            Err(RunError::Case(reason)) => Ok(End::Failed(reason)),
            Err(RunError::Progress(error)) => Err(error),
        }
    }

    fn execute(
        &mut self,
        loaded: &LoadedCases<'_>,
        case: &Case,
        source: &Path,
        output: &Path,
        quint: &OsStr,
        workers: &Integer,
    ) -> Result<End, RunError> {
        #[cfg(test)]
        {
            self.child_status = None;
        }
        let f = case.fields();
        let directory = output.join(plain(&f.name)?);
        mkdir(&directory)?;
        let dispatch = loaded.dispatch();
        let inputs = dispatch.inputs(case, source).map_err(|e| e.0)?;
        for (name, text) in &inputs {
            write_new(&directory.join(plain(name)?), text.as_bytes(), None)?;
        }
        let config = format!("{{\"workers\": {workers}}}\n");
        write_new(&directory.join("tlc.json"), config.as_bytes(), None)?;
        let claim = if f.command == Command::Tlc {
            match claim_port(free_port, self.interrupt)
                .map_err(|e| format!("{}: cannot claim a loopback port: {e}", f.name))?
            {
                PortClaim::Claimed(port, socket) => Some((port, socket)),
                PortClaim::Stopped(signal) => return stopped(&f.name, signal).map_err(Into::into),
            }
        } else {
            None
        };
        let port = claim.as_ref().map(|(port, _)| *port);
        let argv = loaded
            .command(case, quint, &directory, port)
            .map_err(|e| e.0)?;
        let model = format!("{}.qnt", f.family);
        let declared = match super::traces::differing(case) {
            Some(_) => dispatch.replay_traces(case).map_err(|e| e.0)?,
            None => None,
        };
        let changed = declared.as_ref().map(|declared| (model.as_str(), declared));
        let session = f.family == "session";
        let replay = (f.command == Command::Replay)
            .then(|| replay_environment(quint, session, changed, &directory, self.environ))
            .transpose()?;
        let jar = match self.jar {
            _ if f.temporal().is_none() => None,
            None => return Err(format!("{}: the run holds no TLA+ tools jar", f.name).into()),
            held => held,
        };
        let mut uncolored = match jar {
            Some(jar) => tlc_environment(&directory, &jar.path, self.environ)
                .map_err(|e| format!("{}: {e}", f.name))?,
            None => self.environ.clone(),
        };
        environ::set(&mut uncolored, "FORCE_COLOR", "0".into());
        if f.command == Command::Tlc {
            server_environment(&mut uncolored);
        }
        let (cwd, environ) = replay
            .as_ref()
            .map_or((directory.as_path(), &uncolored), |environ| {
                (
                    source
                        .parent()
                        .filter(|path| !path.as_os_str().is_empty())
                        .unwrap_or(Path::new(".")),
                    environ,
                )
            });
        let mut started_argv = argv.clone();
        if f.command == Command::Replay
            && started_argv.starts_with(&["cargo".into(), "test".into()])
            && !started_argv[2..].iter().any(|arg| arg == "--locked")
        {
            started_argv.insert(2, "--locked".into());
        }
        let limit =
            deadline(f.deadline.as_ref(), self.seconds).map_err(|e| format!("{}: {e}", f.name))?;
        let started = Instant::now();
        line(self.out, format_args!("RUN  {}", f.name)).map_err(RunError::Progress)?;
        let log_path = directory.join(LOG_NAME);
        let log = create_log(&log_path).map_err(|e| at(&log_path, e))?;
        let ended = bounded(self.interrupt, limit, self.grace, || {
            let child = case_child(&started_argv, cwd, environ, &log)?;
            #[cfg(test)]
            if let Some(hook) = self.start_hook {
                hook(&directory);
            }
            Ok(child)
        });
        #[cfg(test)]
        {
            self.child_status = match &ended {
                Ok(Bounded::Exited(status)) => Some(*status),
                Ok(Bounded::Deadline) => Some(124),
                _ => None,
            };
        }
        let retained = if let Ok(Bounded::Exited(status)) = &ended
            && !incomplete(*status)
        {
            read_case_log(&log, &log_path)
        } else {
            Ok(Vec::new())
        };
        close(log).map_err(|e| at(&log_path, e))?;
        drop(claim);
        let status = match ended.map_err(|e| format!("{}: {e}", f.name))? {
            Bounded::Stopped(signal) => return stopped(&f.name, signal).map_err(Into::into),
            Bounded::Deadline => 124,
            Bounded::Exited(status) => status,
        };
        // The log of the Apalache server stays where the case does not pass.
        if !directory.join("_apalache-out/server").is_dir() {
            clean_apalache(&directory)?;
        }
        if incomplete(status) {
            return Ok(End::Incomplete(format!(
                "{}: incomplete command exit {status}",
                f.name
            )));
        }
        let log = retained?;
        let log = newlines(String::from_utf8(log).map_err(|e| at(&log_path, e))?);
        let status = Value::Integer(Integer::from(
            u64::try_from(status).map_err(|e| e.to_string())?,
        ));
        let staged = |name: &str| {
            let path = plain(name)?;
            read_bounded(&directory, path, WORKING_INPUT_LIMIT, close)
                .map_err(|e| at(&directory.join(path), e))
        };
        // The session replay's roster and the digest of its model come from this one read.
        let mut model = None;
        let session = match (f.family.as_str(), f.command) {
            ("session", Command::Replay) => {
                let path = directory.join(super::session::MODEL);
                let read = model.insert(staged(super::session::MODEL)?);
                let text = str::from_utf8(read.bytes()).map_err(|e| at(&path, e))?;
                super::SessionModel::new(text, &path).map_err(|e| e.0)?
            }
            ("session", Command::Simulate) => {
                let model = loaded
                    .model("session")
                    .ok_or_else(|| format!("{}: the load holds no session model", f.name))?;
                let path = source.join(super::session::MODEL);
                super::SessionModel::new(model, &path).map_err(|e| e.0)?
            }
            _ => super::SessionModel::no_session(),
        };
        let facts = super::judge(dispatch, case, &log, &status, &session).map_err(|e| match e {
            Refused::Mismatch(reason)
            | Refused::Incomplete(reason)
            | Refused::Value(reason)
            | Refused::Key(reason) => reason,
        })?;
        let string = |text: &str| Value::String(Text::from(text));
        let mut digests = Object::new();
        for (name, text) in &inputs {
            let read = match model.take_if(|_| name == super::session::MODEL) {
                Some(read) => read,
                None => staged(name)?,
            };
            // A record gives each file's digest as it stands behind the run. The control's log is held to the text staged.
            if changed.is_some() && read.bytes() != text.as_bytes() {
                let path = directory.join(name);
                return Err(at(&path, "is not the text that the runner staged").into());
            }
            digests.insert(name.as_str(), string(read.digest()));
        }
        super::ran_staged(case, &facts, &digests)?;
        clean_apalache(&directory)?;
        let seconds = Value::Float(started.elapsed().as_secs_f64());
        let Some(Value::Float(seconds)) = python::round(&seconds, 2) else {
            unreachable!("rounding a float returns a float")
        };
        line(
            self.out,
            format_args!("PASS {} ({}s)", f.name, python::repr_float(seconds)),
        )
        .map_err(RunError::Progress)?;
        let mut record = Object::new();
        record.insert("case", string(&f.name));
        record.insert(
            "command",
            Value::Array(
                argv.iter()
                    .skip(1)
                    .map(|arg| Value::String(Text::from_os(arg)))
                    .collect(),
            ),
        );
        record.insert(
            "expected",
            string(match f.expected {
                Expected::Ok => "ok",
                Expected::Violation => "violation",
            }),
        );
        record.insert("returncode", status);
        record.insert("seconds", Value::Float(seconds));
        record.insert(
            "port",
            port.map_or(Value::Null, |port| {
                Value::Integer(Integer::from(u64::from(port)))
            }),
        );
        if let Some(jar) = jar {
            record.insert("tools_jar", string(&jar.digest));
        }
        let (member, stated) = dispatch.stated(case).map_err(|e| e.0)?;
        record.insert(member, Value::Object(stated));
        for (key, value) in facts.into_members() {
            record.insert(key, value);
        }
        record.insert("inputs", Value::Object(digests));
        Ok(End::Passed(Value::Object(record)))
    }
}
