//! One Python child checks the hardware lane's registry rows against a manifest's profiles. The child
//! loads `scripts/hardware-lane.py`.
//!
//! Both callers trust the checkout at `root`. [`registry_rows`] sets the working directory to `root`
//! and needs an absolute root; [`registry_rows_under`] inherits the working directory. Until
//! the child is reaped, its caller keeps SIGCHLD at its default disposition or at a handler, with
//! `SA_NOCLDWAIT` clear in both cases, and keeps SIGPIPE ignored while the profiles are written.
//! `profiles` nests at most [`json::MAX_DEPTH`] levels deep: [`json::text`] recurses once for each
//! level. The child runs the checkout's own lane file with the caller's authority.

use std::ffi::OsStr;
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
const WRITER_GRACE: Duration = Duration::from_secs(2);

/// The child's program, run as `<python> -I -B -c REGISTRY <lane file>` with the manifest's
/// `profiles` as JSON on standard input. Ahead of the lane file's load it duplicates descriptor 1 for
/// its reply and points descriptor 1 at descriptor 2. It gives `sys.stdout` and `sys.__stdout__` one
/// stream on descriptor 1 that has the encoding and the error handler of the interpreter's standard
/// output and passes each write to the descriptor at once, so text the lane file writes before it
/// fails stands ahead of the traceback; text written at the interpreter's exit can follow the
/// traceback. What the lane file writes to standard output, and what a child it starts writes to
/// descriptor 1, reaches the child's standard error. The duplicate closes on exec, and a process
/// forked through `os.fork` closes its copy. A line that the lane's own process writes to the
/// duplicate's number makes the reply two lines, which [`registry_rows`] reads as a malformed reply.
/// Where the number is closed or names another file than the one the program duplicated, the
/// program raises `OSError` ahead of its write and exits nonzero. Otherwise it writes one line
/// to the duplicate and exits 0: `{}` where `registry_rows` of the loaded lane file returns,
/// `{"refused": <text>}` where that call raises the lane's `Stop`, and
/// `{"fault": "<class>: <text>"}` where it raises a class of `FAULTS`.
const REGISTRY: &str = r#"import importlib.util, io, json, os, sys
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
/// output streams and the child's exit; at the limit the child alone takes SIGKILL and the wait for it
/// has no bound.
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
    let lane_file = root.join("scripts").join(LANE_FILE);
    let args = [
        OsStr::new("-I"),
        OsStr::new("-B"),
        OsStr::new("-c"),
        OsStr::new(REGISTRY),
        lane_file.as_os_str(),
    ];
    let input = json::text(profiles);
    let ended = output_within(python, &args, root, environ, Some(input.as_bytes()), limit)
        .map_err(|refusal| system(refusal.sentence()))?;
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
            code,
            ": ",
            last
        )));
    }
    read_reply(&output.stdout)
}

fn read_reply(bytes: &[u8]) -> Result<(), hardware_lane::Error> {
    let unformed = || {
        let reply = String::from_utf8_lossy(bytes);
        system(text!(
            "the registry's child replied ",
            Text::from(reply.as_ref()).repr()
        ))
    };
    let line = std::str::from_utf8(bytes)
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
            Err(hardware_lane::Error::Refused(said.clone()))
        }
        (Some((key, Value::String(said))), None) if *key == "fault" => {
            Err(system(text!("the registry's check raised ", said)))
        }
        _ => Err(unformed()),
    }
}

fn system(sentence: impl std::fmt::Display) -> hardware_lane::Error {
    hardware_lane::Error::System(io::Error::other(sentence.to_string()))
}

/// Checks the lane's registry against `profiles` in the caller's working directory. The `python3`
/// on `environ`'s PATH runs [`REGISTRY`] against the lane file under `root` with the profiles on stdin.
/// [`host_stop::output`] counts `limit` from spawn to exit and the end of both streams. The caller
/// remains the child's sole waiter and waits as long as reaping takes. An interrupted output wait
/// returns the signal immediately. After any other output result, the two-second writer grace starts
/// on entry to `wait_written`; a raised signal ends that wait. The writer can outlive either an
/// interruption or an expired grace; the caller keeps
/// SIGPIPE ignored while the writer holds the pipe, including after either return.
///
/// # Errors
///
/// A raised signal interrupts the caller. The inner error is [`hardware_lane::Error::Refused`]
/// for the lane's refusal and [`hardware_lane::Error::System`] for a fault, a child or pipe
/// failure, or a malformed reply.
pub fn registry_rows_under(
    record: &mut Record<'_>,
    environ: &Environ,
    limit: Duration,
    root: &Path,
    profiles: &Value,
) -> Result<Result<(), hardware_lane::Error>, Interrupted> {
    record.read()?;
    let Some(program) = host_stop::find(environ, "python3") else {
        return Ok(Err(system(
            "no directory of PATH holds an executable python3",
        )));
    };
    let (reader, mut writer) = match io::pipe() {
        Ok(ends) => ends,
        Err(error) => {
            return Ok(Err(system(format_args!(
                "the profiles' pipe failed: {error}"
            ))));
        }
    };
    let mut command = Command::new(program);
    command
        .args(["-I", "-B", "-c", REGISTRY])
        .arg(root.join("scripts").join(LANE_FILE))
        .env_clear()
        .stdin(reader);
    environ::give(&mut command, environ);
    let bytes = json::text(profiles);
    let (done, written) = mpsc::channel();
    if let Err(error) = thread::Builder::new().spawn(move || {
        let _ = done.send(writer.write_all(bytes.as_bytes()));
    }) {
        return Ok(Err(system(format_args!(
            "the profiles' writer did not start: {error}"
        ))));
    }
    record.read()?;
    let answered = match host_stop::output(record, command, &["the registry's check"], limit) {
        Err(host_stop::Ended::Interrupted(signal)) => return Err(signal),
        Err(host_stop::Ended::Failed(failed)) => Err(failed),
        Ok(answer) => Ok(answer),
    };
    let unwritten = wait_written(record, Instant::now, |wait| written.recv_timeout(wait))?;
    Ok(match (answered, unwritten) {
        (Err(failed), None) => Err(system(failed)),
        (Err(failed), Some(write)) => Err(system(format_args!(
            "{failed}; the profiles' write {write}"
        ))),
        (Ok(_), Some(write)) => Err(system(format_args!(
            "the profiles did not reach the registry whole: the write {write}"
        ))),
        (Ok(answer), None) => read_reply(answer.as_bytes()),
    })
}

/// A late receive can take a queued result. A signal raised at the record read after the last
/// receive takes priority over the writer's result. `None` means the write succeeded.
fn wait_written(
    record: &mut Record<'_>,
    now: impl Fn() -> Instant,
    mut receive: impl FnMut(Duration) -> Result<io::Result<()>, mpsc::RecvTimeoutError>,
) -> Result<Option<String>, Interrupted> {
    let end = now() + WRITER_GRACE;
    let unwritten = loop {
        record.read()?;
        let left = end.saturating_duration_since(now());
        match receive(left.min(SLICE)) {
            Ok(Ok(())) => break None,
            Ok(Err(error)) => break Some(format!("ended with: {error}")),
            Err(mpsc::RecvTimeoutError::Timeout) if left > SLICE => {}
            Err(_) => break Some("did not end".to_owned()),
        }
    };
    record.read()?;
    Ok(unwritten)
}

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
