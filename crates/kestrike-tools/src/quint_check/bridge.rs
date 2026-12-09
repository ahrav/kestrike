use std::ffi::OsString;
use std::io::{self, Write};
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::json::{self, Value};
use crate::process::{
    self, Environment, Interrupt, Interrupted, captured_within, exec_last, exit_code,
};

#[path = "bridge_case.rs"]
mod bridge_case;
pub(super) use bridge_case::{LegacyCase, roster, signal_exit};

/// The script, as a path below the checkout's top.
const SCRIPT: &str = "quint/check.py";

/// The program `python3 -c` runs with the script's path as `sys.argv[1]`. It writes one JSON object:
/// `cases`, each case's fields in the order of `dataclasses.fields(Case)`, then `inputs`, the script's
/// `inputs(case, source)`, and `module`, the projection module of a join case other than its
/// typecheck and null otherwise; or `refused`, the text of the `ValueError` that `cases()`, `inputs`
/// or `projection` raised. `@dataclass` reads the module from `sys.modules` to resolve the
/// annotations of `Case`, so the program registers `check` in `sys.modules` before executing
/// `check`.
const IMPORT: &str = "\
import dataclasses, importlib.util, json, pathlib, sys
path = pathlib.Path(sys.argv[1])
spec = importlib.util.spec_from_file_location('check', path)
check = sys.modules['check'] = importlib.util.module_from_spec(spec)
spec.loader.exec_module(check)
source = path.resolve().parent
";

const CASES: &str = "\
registered = frozenset(sys.argv[2:])
names = [field.name for field in dataclasses.fields(check.Case)]
def listed(case):
    projected = case.family == 'join' and case.command != 'typecheck'
    module = check.join_checks.projection(case)[1]['module'] if projected else None
    fields = {name: getattr(case, name) for name in names}
    return {**fields, 'inputs': check.inputs(case, source), 'module': module}
try:
    made = [listed(case) for case in check.cases() if case.family not in registered]
except ValueError as error:
    json.dump({'refused': str(error)}, sys.stdout)
else:
    json.dump({'cases': made}, sys.stdout)
";

/// The timeout `captured_within` enforces on the child of [`made`].
const LISTING: Duration = Duration::from_secs(120);

/// What the script's `cases()` gave.
#[derive(Debug)]
pub enum Made {
    Cases(Vec<Value>),
    /// `str(error)` of the `ValueError` that `cases()` raised.
    Refused(String),
}

/// `made` starts `python3 -I -B -c` with [`CASES`] and `<top>/quint/check.py`, once, and copies the
/// child's standard error to this process's standard error.
///
/// # Errors
///
/// `made` returns a one-line error if starting, reading or waiting for the child fails, if the child
/// exceeds [`LISTING`] or exits unsuccessfully, or if its output is not a JSON object whose one member
/// is `cases` with an array or `refused` with a text.
pub fn made(top: &Path, registered: &[&str]) -> Result<Made, String> {
    match response(top, CASES, registered, &Interrupt::new()).map_err(|error| match error {
        LookupError::Fault(reason) => reason,
        LookupError::Stopped(Interrupted(signal)) => {
            format!("the listing stopped on signal {signal}")
        }
    })? {
        (name, Value::Array(cases)) if name == "cases" => Ok(Made::Cases(cases)),
        (name, Value::String(sentence)) if name == "refused" => sentence
            .to_str()
            .map(|sentence| Made::Refused(sentence.to_owned()))
            .ok_or_else(unlisted),
        _ => Err(unlisted()),
    }
}

fn unlisted() -> String {
    "the script's cases are no listing".into()
}

#[derive(Debug)]
pub(super) enum LookupError {
    Fault(String),
    Stopped(Interrupted),
}

impl From<String> for LookupError {
    fn from(reason: String) -> Self {
        Self::Fault(reason)
    }
}

fn response(
    top: &Path,
    program: &str,
    extra: &[&str],
    interrupt: &Interrupt,
) -> Result<(String, Value), LookupError> {
    if let Some(signal) = interrupt.recorded() {
        return Err(LookupError::Stopped(Interrupted(signal)));
    }
    process::refuse_ignored_sigchld()
        .map_err(|reason| format!("python3 cannot be started: {reason}"))?;
    let mut command = Command::new("python3");
    command
        .args(["-I", "-B", "-c", &format!("{IMPORT}{program}")])
        .arg(top.join(SCRIPT))
        .args(extra)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    exec_last(&mut command, Environment::Inherited)
        .map_err(|error| format!("python3 cannot be started: {error}"))?;
    let child = command
        .spawn()
        .map_err(|error| format!("python3 cannot be started: {error}"))?;
    let output = captured_within(child, LISTING, interrupt)
        .map_err(LookupError::Stopped)?
        .map_err(|error| format!("the script's cases cannot be read: {error}"))?
        .ok_or_else(|| {
            format!(
                "the script's cases took more than {} seconds",
                LISTING.as_secs()
            )
        })?;
    let _ = io::stderr().write_all(&output.stderr);
    if !output.status.success() {
        return Err(format!(
            "the script's cases end with exit {}",
            exit_code(output.status)
        )
        .into());
    }
    let text = std::str::from_utf8(&output.stdout).map_err(|_| unlisted())?;
    let Ok(Value::Object(listing)) = json::parse_unique(text) else {
        return Err(unlisted().into());
    };
    let mut members = listing.into_members();
    match (members.next(), members.next()) {
        (Some((key, value)), None) => Ok((key.to_str().ok_or_else(unlisted)?.to_owned(), value)),
        _ => Err(unlisted().into()),
    }
}

/// `run` replaces this process with `python3 <top>/quint/check.py` and `args`, so the script keeps
/// this process's ID, working directory, environment and streams; `run` prefixes a relative `top`
/// with `./`, so `python3` reads the script's path as a file name. `run` returns only where the
/// replacement fails: it writes one line to standard error and returns 2.
pub fn run(top: &Path, args: &[OsString]) -> u8 {
    let mut command = Command::new("python3");
    command
        .arg(Path::new(".").join(top).join(SCRIPT))
        .args(args);
    let error = match exec_last(&mut command, Environment::Inherited) {
        Ok(()) => command.exec(),
        Err(error) => error,
    };
    let _ = writeln!(
        io::stderr(),
        "quint-check: error: python3 cannot be started: {error}"
    );
    2
}

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Instant;

    use super::*;
    use crate::paths::tests::Scratch;
    use crate::process::{Leader, leader};

    #[test]
    fn the_roster_refuses_auto_reaping_before_starting_python() {
        use crate::restart::{rerun, started_again};

        const START: &str = "KESTRIKE_QUINT_ROSTER_SIGCHLD";
        if let Some(top) = started_again(START) {
            let source = top.join("quint");
            std::fs::create_dir(&source).unwrap();
            std::fs::File::create_new(source.join("check.py"))
                .unwrap()
                .write_all(b"import pathlib\npathlib.Path(__file__).with_name('started').touch()\n")
                .unwrap();
            // SAFETY: only this isolated test runs in the subprocess. SIG_IGN is a valid action.
            let previous = unsafe { libc::signal(libc::SIGCHLD, libc::SIG_IGN) };
            assert_ne!(previous, libc::SIG_ERR);
            let result = roster(&top, &Interrupt::new(), &[]);
            assert!(
                matches!(result, Err(LookupError::Fault(reason)) if reason == format!("python3 cannot be started: {}", process::SIGCHLD_IGNORED))
            );
            assert!(!source.join("started").try_exists().unwrap());
            return;
        }
        rerun(
            Command::new(std::env::current_exe().unwrap()),
            module_path!(),
            "the_roster_refuses_auto_reaping_before_starting_python",
            START,
        );
    }

    #[test]
    fn a_signal_during_roster_startup_stops_and_reaps_the_interpreter() {
        let scratch = Scratch::new("quint-roster-stop");
        let source = scratch.0.join("quint");
        std::fs::create_dir(&source).unwrap();
        std::fs::File::create_new(source.join("check.py"))
            .unwrap()
            .write_all(b"import os, pathlib, time\nwith pathlib.Path(__file__).with_name('started').open('x') as f:\n    f.write(str(os.getpid()))\ntime.sleep(8)\n")
            .unwrap();
        let marker = source.join("started");
        let interrupt = Interrupt::new();
        thread::scope(|scope| {
            let listed = scope.spawn(|| roster(&scratch.0, &interrupt, &[]));
            let until = Instant::now() + Duration::from_secs(5);
            let pid = loop {
                if let Ok(pid) = std::fs::read_to_string(&marker)
                    .and_then(|pid| pid.parse::<u32>().map_err(io::Error::other))
                {
                    break pid;
                }
                assert!(Instant::now() < until, "the interpreter writes its PID");
                thread::sleep(Duration::from_millis(10));
            };
            let start = Instant::now();
            interrupt.record(libc::SIGTERM);
            assert!(matches!(
                listed.join().unwrap(),
                Err(LookupError::Stopped(Interrupted(libc::SIGTERM)))
            ));
            assert!(start.elapsed() < Duration::from_secs(5));
            assert_eq!(leader(pid).unwrap(), Leader::Reaped);
        });
    }

    #[test]
    fn the_listing_bridge_builds_inputs_only_for_legacy_families() {
        let scratch = Scratch::new("quint-listing-legacy");
        let source = scratch.0.join("quint");
        std::fs::create_dir(&source).unwrap();
        std::fs::write(
            source.join("check.py"),
            r#"
from dataclasses import dataclass
@dataclass
class Case:
    family: str

def cases():
    return [Case("coverage"), Case("legacy")]

def inputs(case, source):
    if case.family == "coverage":
        raise ValueError("coverage input refused")
    return {"case.qnt": "legacy input"}
"#,
        )
        .unwrap();
        assert!(
            matches!(made(&scratch.0, &[]).unwrap(), Made::Refused(text) if text == "coverage input refused")
        );
        let Made::Cases(cases) = made(&scratch.0, &["coverage"]).unwrap() else {
            panic!("legacy cases listed")
        };
        let expected = json::parse_unique(
            r#"[{"family":"legacy","inputs":{"case.qnt":"legacy input"},"module":null}]"#,
        )
        .unwrap();
        assert_eq!(Value::Array(cases), expected);
    }
}
