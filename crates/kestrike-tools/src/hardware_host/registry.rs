//! One Python child checks the hardware lane's registry rows against a manifest's profiles. The child
//! loads `scripts/hardware-lane.py`.
//!
//! The child runs in `root` and takes `root` joined with `scripts/hardware-lane.py` as its argument,
//! so a caller of `registry_rows` passes an absolute `root`. The call is the child's one waiter: until
//! the child is reaped, its caller keeps SIGCHLD at its default disposition or at a handler, with
//! `SA_NOCLDWAIT` clear in both cases, and keeps SIGPIPE ignored while the profiles are written.
//! `profiles` nests at most [`json::MAX_DEPTH`] levels deep: [`json::text`] recurses once for each
//! level. The child runs the checkout's own lane file with the caller's authority.

use std::ffi::OsStr;
use std::io;
use std::path::Path;
use std::time::Duration;

use crate::environ::Environ;
use crate::hardware_lane;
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
    let system =
        |sentence: Text| hardware_lane::Error::System(io::Error::other(sentence.to_string()));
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
    let unformed = || {
        let reply = String::from_utf8_lossy(&output.stdout);
        system(text!(
            "the registry's child replied ",
            Text::from(reply.as_ref()).repr()
        ))
    };
    let line = std::str::from_utf8(&output.stdout)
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

#[cfg(test)]
#[path = "registry_tests.rs"]
mod tests;
