//! One Python child checks the hardware lane's registry rows against a manifest's profiles. The child
//! loads `scripts/hardware-lane.py`.
//!
//! The child runs in `root` and takes `root` joined with `scripts/hardware-lane.py` as its argument,
//! so a caller of `registry_rows` passes an absolute `root`; `registry_rows_recorded` resolves its
//! `root` against the caller's working directory. The call is
//! the child's one waiter: until the child is reaped, its caller keeps SIGCHLD at its default
//! disposition or at a handler, with `SA_NOCLDWAIT` clear in both cases, and keeps SIGPIPE ignored
//! while the profiles are written. `profiles` nests at most [`json::MAX_DEPTH`] levels deep:
//! [`json::text`] recurses once for each level. The child runs the checkout's own lane file with the
//! caller's authority.

use std::ffi::{OsStr, OsString};
use std::fmt;
use std::io::{self, Write};
use std::path::Path;
use std::process::Command;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::environ::{self, Environ};
use crate::hardware_lane;
use crate::host_stop::{self, Interrupted, Record, SLICE};
use crate::json::{self, Value};
use crate::measurement_frame::child::{Ended, output_within};
use crate::python::returncode;
use crate::text::{Text, text};

const LANE_FILE: &str = "hardware-lane.py";

/// The child's program, run as `<python> -I -B -c REGISTRY <lane file>` with the manifest's
/// `profiles` as JSON on standard input. Ahead of the lane file's load it duplicates descriptor 1 for
/// its reply and points descriptor 1 at descriptor 2. It gives `sys.stdout` and `sys.__stdout__` one
/// stream on descriptor 1 that has the encoding and the error handler of the interpreter's standard
/// output and passes each write to the descriptor at once, so text the lane file writes before it
/// fails stands ahead of the traceback; text written at the interpreter's exit can follow the
/// traceback. What the lane file writes to standard output, and what a child it starts writes to
/// descriptor 1, reaches the child's standard error. The duplicate closes on exec, and a process
/// forked through `os.fork` closes its copy. A line that the lane's own process writes to the
/// duplicate's number makes the reply two lines, which [`registry_rows`] and
/// [`registry_rows_recorded`] reject as malformed.
/// Where the number is closed or names another file than the one the program duplicated, the
/// program raises `OSError` ahead of its write and exits nonzero. Otherwise it writes one line
/// to the duplicate and exits 0: `{}` where `registry_rows` of the loaded lane file returns,
/// `{"refused": <text>}` where that call raises the lane's `Stop`, and
/// `{"fault": "<class>: <text>"}` where it raises a class of `FAULTS`.
pub const REGISTRY: &str = r#"import importlib.util, io, json, os, sys
FAULTS = (OSError, ValueError, KeyError, TypeError, AttributeError, IndexError, RecursionError,
          ArithmeticError, MemoryError)
kept = [os.dup(1)]
held = os.fstat(kept[0])


def released():
    while kept:
        os.close(kept.pop())


os.register_at_fork(after_in_child=released)
os.dup2(2, 1)
sys.stdout = sys.__stdout__ = io.TextIOWrapper(
    io.FileIO(1, "w", closefd=False), sys.stdout.encoding, sys.stdout.errors, write_through=True)
spec = importlib.util.spec_from_file_location("hardware_lane", sys.argv[1])
lane = importlib.util.module_from_spec(spec)
spec.loader.exec_module(lane)
profiles = json.loads(sys.stdin.read())
try:
    lane.registry_rows(profiles)
except lane.Stop as error:
    reply = {"refused": str(error)}
except FAULTS as error:
    reply = {"fault": f"{type(error).__name__}: {error}"}
else:
    reply = {}
out = kept.pop()
if not os.path.samestat(os.fstat(out), held):
    raise OSError("the reply's descriptor names another file than the child's standard output")
with os.fdopen(out, "w") as stream:
    stream.write(json.dumps(reply) + "\n")
"#;

/// `registry_rows` checks the hardware lane's registry rows against `profiles`: `python` runs
/// [`REGISTRY`] in `root` with `environ` and `limit`, passing the lane file's path
/// `<root>/scripts/hardware-lane.py`. Each call starts its own child; the caller keeps a check that
/// passed. The limit counts from the spawn's return over the write of the input, the end of both
/// output streams and the child's exit; at the limit a child that has not exited takes SIGKILL, and
/// the call can wait indefinitely to reap it.
///
/// # Preconditions
///
/// `root` is absolute, since the child runs in `root` and takes the lane file's path from it. The call
/// is the child's one waiter: until the child is reaped, the caller keeps SIGCHLD at its default
/// disposition or at a handler, with `SA_NOCLDWAIT` clear in both cases, and keeps SIGPIPE ignored
/// while the profiles are written. `profiles` nests at most [`json::MAX_DEPTH`] levels deep, since
/// [`json::text`] recurses once for each level.
///
/// # Errors
///
/// [`hardware_lane::Error::Refused`] with the text of a `refused` reply, and
/// [`hardware_lane::Error::System`] with `the registry's check raised <class>: <text>` for a `fault`
/// reply, naming the child where it fails to start, exceeds `limit`, exits with a nonzero status or
/// returns a malformed reply, and with the error message of [`output_within`], which names the
/// program.
pub fn registry_rows(
    python: &OsStr,
    environ: &Environ,
    limit: Duration,
    root: &Path,
    profiles: &Value,
) -> Result<(), hardware_lane::Error> {
    let system =
        |sentence: Text| hardware_lane::Error::System(io::Error::other(sentence.to_string()));
    let input = json::text(profiles);
    let ended = output_within(
        python,
        &argv(root),
        root,
        environ,
        Some(input.as_bytes()),
        limit,
    )
    .map_err(|refusal| system(refusal.sentence().clone()))?;
    let output = match ended {
        Ended::Exited(output) => output,
        Ended::Unstarted(error) => {
            return Err(system(text!(
                "the registry's child does not start: ",
                error.to_string()
            )));
        }
        Ended::Passed(_) => {
            return Err(system(text!(
                "the registry's child passed its limit of ",
                limit.as_secs_f64().to_string(),
                " seconds"
            )));
        }
    };
    let code = returncode(output.status);
    if code != 0 {
        let said = String::from_utf8_lossy(&output.stderr);
        let last = said.trim().lines().last().unwrap_or_default().to_owned();
        return Err(system(text!(
            "the registry's child exited ",
            code.to_string(),
            ": ",
            last
        )));
    }
    replied(&output.stdout).map_err(|said| match said {
        Said::Refused(said) => hardware_lane::Error::Refused(said),
        Said::Fault(sentence) => system(sentence),
    })
}

fn argv(root: &Path) -> [OsString; 5] {
    [
        OsString::from("-I"),
        OsString::from("-B"),
        OsString::from("-c"),
        OsString::from(REGISTRY),
        root.join("scripts").join(LANE_FILE).into_os_string(),
    ]
}

enum Said {
    Refused(Text),
    /// `Fault` holds `the registry's check raised <fault string>` for a `fault` reply and
    /// `the registry's child replied <repr>` for a malformed reply.
    Fault(Text),
}

fn replied(stdout: &[u8]) -> Result<(), Said> {
    let unformed = || {
        let reply = String::from_utf8_lossy(stdout);
        Said::Fault(text!(
            "the registry's child replied ",
            Text::from(reply.as_ref()).repr()
        ))
    };
    let line = std::str::from_utf8(stdout)
        .ok()
        .and_then(|reply| reply.strip_suffix('\n'))
        .filter(|line| !line.contains('\n'))
        .ok_or_else(unformed)?;
    let Ok(Value::Object(reply)) = json::parse_unique(line) else {
        return Err(unformed());
    };
    let mut members = reply.iter();
    match (members.next(), members.next()) {
        (None, _) => Ok(()),
        (Some((key, Value::String(said))), None) if *key == "refused" => {
            Err(Said::Refused(said.clone()))
        }
        (Some((key, Value::String(said))), None) if *key == "fault" => {
            Err(Said::Fault(text!("the registry's check raised ", said)))
        }
        _ => Err(unformed()),
    }
}

const PYTHON: &str = "python3";

const NAMED: [&str; 1] = ["the registry's check"];

const WRITER_GRACE: Duration = Duration::from_secs(2);

/// The error of [`registry_rows_recorded`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Checked {
    /// The lane's `Stop` refused the profiles with this text.
    Refused(Text),
    Fault(Text),
    /// A read of the caller's record raised this signal.
    Interrupted(Interrupted),
}

impl fmt::Display for Checked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(said) | Self::Fault(said) => said.fmt(f),
            Self::Interrupted(raised) => raised.fmt(f),
        }
    }
}

impl std::error::Error for Checked {}

fn checked(said: Said) -> Checked {
    match said {
        Said::Refused(said) => Checked::Refused(said),
        Said::Fault(sentence) => Checked::Fault(sentence),
    }
}

fn fault(words: impl fmt::Display) -> Checked {
    Checked::Fault(Text::from(words.to_string()))
}

/// `registry_rows_recorded` runs the check of [`registry_rows`] under the caller's `record`: the
/// `python3` that the `PATH` of `environ` names runs [`REGISTRY`] in `root` with `environ` alone, a
/// writer thread writes `profiles` to its standard input through a pipe, and
/// [`host_stop::output`] waits for the child under `record` and `limit`. At the limit or a raised
/// signal `output` sends SIGKILL to a child it has not reaped and then can wait indefinitely to reap
/// it; a descendant that holds one of the child's streams can outlive the call. `root` and the path
/// that the `PATH` search gives take their lexical absolute form against the caller's working
/// directory ahead of the spawn, since the child runs in `root`; a path that passes through
/// `/proc/self/cwd` names its file from `root`. `registry_rows_recorded` reads the reply text
/// `output` returns, with `\r\n` and `\r` read as `\n`. If `output` reports a signal,
/// `registry_rows_recorded` returns `Checked::Interrupted` at once.
///
/// # Preconditions
///
/// Those of [`registry_rows`], but for `root`, which can be relative. SIGPIPE stays ignored until the
/// writer thread's write returns. If the calling process ignores `SIGPIPE` or its handler returns, a
/// `write_all` to a pipe whose last reader has closed returns `EPIPE` to the writer; under the
/// default action of `SIGPIPE` that write ends the process.
///
/// # Errors
///
/// [`Checked::Interrupted`] for a signal a read of `record` raised, [`Checked::Refused`] with the
/// text of a `refused` reply, and [`Checked::Fault`] for a `fault` or malformed reply, an
/// environment name holding `=` past its first byte, no `python3`
/// on the `PATH`, a `root` or program path with no absolute form, a pipe or writer that fails to
/// start, a [`host_stop::Ended::Failed`] error from `output`, and
/// a reply whose write of the profiles failed or still runs 2 s after `output` returns.
pub fn registry_rows_recorded(
    record: &mut Record<'_>,
    environ: &Environ,
    limit: Duration,
    root: &Path,
    profiles: &Value,
) -> Result<(), Checked> {
    record.read().map_err(Checked::Interrupted)?;
    environ::check(environ)
        .map_err(|error| fault(format_args!("the registry's check gave no answer: {error}")))?;
    let Some(program) = host_stop::find(environ, PYTHON) else {
        return Err(fault("no directory of PATH holds an executable python3"));
    };
    let program = std::path::absolute(&program).map_err(|error| {
        fault(format_args!(
            "the path {} has no absolute form: {error}",
            program.display()
        ))
    })?;
    let root = std::path::absolute(root).map_err(|error| {
        fault(format_args!(
            "the root {} has no absolute form: {error}",
            root.display()
        ))
    })?;
    let (reader, writer) =
        io::pipe().map_err(|error| fault(format_args!("the profiles' pipe failed: {error}")))?;
    let mut command = Command::new(program);
    command
        .args(argv(&root))
        .current_dir(&root)
        .env_clear()
        .stdin(reader);
    environ::give(&mut command, environ);
    let bytes = json::text(profiles).into_bytes();
    let (done, written) = mpsc::channel();
    let spawned = thread::Builder::new().spawn(move || {
        let mut writer = writer;
        // `writer` closes when this closure returns, after the send of the `write_all` result.
        let _ = done.send(writer.write_all(&bytes));
    });
    if let Err(error) = spawned {
        return Err(fault(format_args!(
            "the profiles' writer did not start: {error}"
        )));
    }
    record.read().map_err(Checked::Interrupted)?;
    // `output` takes `command`, which owns this process's copy of `reader`. Once `output` drops it
    // and all other read handles close, a pending write raises `SIGPIPE`; where the process ignores
    // it or its handler returns, `write_all` reports a broken pipe.
    let answered = match host_stop::output(record, command, &NAMED, limit) {
        Err(host_stop::Ended::Interrupted(signal)) => return Err(Checked::Interrupted(signal)),
        Err(host_stop::Ended::Failed(failed)) => Err(failed),
        Ok(reply) => Ok(reply),
    };
    let unwritten = match wait_written(record, &written).map_err(Checked::Interrupted)? {
        Some(Ok(())) => None,
        Some(Err(error)) => Some(format!("ended with: {error}")),
        None => Some("did not end".to_owned()),
    };
    record.read().map_err(Checked::Interrupted)?;
    match (answered, unwritten) {
        (Err(failed), None) => Err(fault(failed)),
        (Err(failed), Some(write)) => {
            Err(fault(format_args!("{failed}; the profiles' write {write}")))
        }
        (Ok(_), Some(write)) => Err(fault(format_args!(
            "the profiles did not reach the registry's check whole: the write {write}"
        ))),
        (Ok(reply), None) => replied(reply.as_bytes()).map_err(checked),
    }
}

/// `wait_written` returns `Ok(None)` if the channel disconnects or a receive with at most [`SLICE`]
/// left in `WRITER_GRACE` times out, and reads `record` before each receive.
fn wait_written(
    record: &mut Record<'_>,
    written: &mpsc::Receiver<io::Result<()>>,
) -> Result<Option<io::Result<()>>, Interrupted> {
    let end = Instant::now() + WRITER_GRACE;
    loop {
        record.read()?;
        let left = end.saturating_duration_since(Instant::now());
        match written.recv_timeout(left.min(SLICE)) {
            Ok(result) => return Ok(Some(result)),
            Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) if left <= SLICE => return Ok(None),
            Err(mpsc::RecvTimeoutError::Timeout) => {}
        }
    }
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
