//! The decision of a run: one pure function over what the run captured and the row's selection.
//!
//! Invariant: exit 0 rests on an `ok` line for every selected test under the one summary line of
//! the selected target in a run that ended with status 0. Every other capture decides as a
//! mismatch, a tool failure or an incomplete run, and none as a credit.

use std::time::Duration;

use super::command::Selection;
use crate::selector::parse_summaries;
use crate::text::Text;

pub const CREDITED: u8 = 0;
pub const MISMATCH: u8 = 1;
pub const FAILURE: u8 = 2;
pub const INCOMPLETE: u8 = 3;

/// The limit of one run of a row's tests, build included, which the detail of a run stopped at
/// it names.
pub const LIMIT: Duration = Duration::from_secs(3_600);

/// The statuses of a command that was stopped ahead of its verdict: 124 of a supervisor's limit,
/// and 128 plus the number of SIGINT, SIGKILL and SIGTERM.
const STOPPED: [i32; 4] = [124, 130, 137, 143];

/// What a run leaves for the decision. `probe` is the first line the toolchain's probe printed at
/// status 0, else empty. `status` is the test command's exit status, 128 plus the signal's number
/// for a command a signal ended, and `None` where the command did not run to an end of its own:
/// the probe differed, the limit passed or, with `signal` set, a signal reached the judge.
#[derive(Debug, Default)]
pub struct Capture {
    pub probe: String,
    pub stdout: String,
    pub stderr: String,
    pub status: Option<i32>,
    pub signal: Option<i32>,
}

/// A run's exit code and the detail line of its receipt.
#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    pub exit: u8,
    pub detail: String,
}

/// The outcome word of a receipt for the exit code `exit`.
pub fn outcome(exit: u8) -> &'static str {
    match exit {
        CREDITED => "credited",
        MISMATCH => "mismatch",
        INCOMPLETE => "incomplete",
        _ => "tool-failure",
    }
}

/// Whether the probe's line names the pinned release: `cargo`, a space and the pin's whole text,
/// with a space or the line's end behind it, so `1.99.0` matches neither `1.99.01` nor
/// `1.99.0-nightly`.
pub fn pinned(probe: &str, pin: &str) -> bool {
    let release = probe
        .strip_prefix("cargo ")
        .and_then(|rest| rest.split(' ').next());
    release == Some(pin)
}

/// The first line of the panic message in the block libtest prints for the failed test `id`. A
/// block without a panic gives its first line that is not blank, and a missing block `no output`.
fn message(stdout: &str, id: &str) -> String {
    let header = format!("---- {id} stdout ----");
    let block = stdout.lines().skip_while(|line| *line != header).skip(1);
    let block: Vec<&str> = block
        .take_while(|line| !line.starts_with("---- ") && *line != "failures:")
        .collect();
    let panic = block
        .iter()
        .position(|line| line.starts_with("thread '") && line.ends_with(':'));
    let said = |line: &&str| !line.trim().is_empty();
    let first = match panic {
        Some(at) => block.get(at + 1).copied().filter(said),
        None => block.iter().copied().find(said),
    };
    first.map_or("no output", str::trim).to_owned()
}

/// `decide` judges the capture of a run of `selection` under the toolchain pin `pin`. The first
/// rule that holds decides:
///
/// 1. A signal stopped the judge: incomplete.
/// 2. The probe failed or names another release than the pin: a tool failure.
/// 3. The limit passed, or the command's status is 124, 130, 137 or 143: incomplete.
/// 4. The streams hold no summary line under the target's `Running` line: a tool failure.
/// 5. A selected test has a `FAILED` line: a mismatch, with the first line of its panic message.
/// 6. A selected test has no `ok` line: a mismatch.
/// 7. The status is 0 under one summary line: credited.
/// 8. Any other capture: a tool failure.
pub fn decide(selection: &Selection, pin: &str, capture: &Capture) -> Verdict {
    let verdict = |exit, detail: String| Verdict { exit, detail };
    if let Some(signal) = capture.signal {
        return verdict(INCOMPLETE, format!("stopped by signal {signal}"));
    }
    if !pinned(&capture.probe, pin) {
        let found = match capture.probe.as_str() {
            "" => "nothing",
            line => line,
        };
        return verdict(
            FAILURE,
            format!("version drift: pinned {pin}, found {found}"),
        );
    }
    let status = match capture.status {
        None => {
            let limit = LIMIT.as_secs();
            return verdict(INCOMPLETE, format!("stopped at the limit of {limit} s"));
        }
        Some(status) if STOPPED.contains(&status) => {
            return verdict(INCOMPLETE, format!("stopped with status {status}"));
        }
        Some(status) => status,
    };
    let target = selection.executable();
    // Cargo names the executable on standard error, and libtest prints its lines on standard
    // output, so the header stands ahead of the lines it names.
    let run = Text::from(format!("{}\n{}", capture.stderr, capture.stdout));
    let summaries = parse_summaries(&run).unwrap_or_default();
    let summary = summaries
        .iter()
        .find(|(name, summary)| name == target && summary.lines() > 0);
    let Some((_, summary)) = summary else {
        return verdict(FAILURE, format!("no summary line for {target}"));
    };
    let tests = &selection.tests;
    if let Some(id) = tests.iter().find(|id| summary.failed_names().contains(id)) {
        let said = message(&capture.stdout, id);
        return verdict(MISMATCH, format!("{id}: failed: {said}"));
    }
    if let Some(id) = tests.iter().find(|id| !summary.ok().contains(id)) {
        return verdict(MISMATCH, format!("{id}: not run"));
    }
    let (count, lines) = (tests.len(), summary.lines());
    if status == 0 && lines == 1 {
        let ids = tests.join(", ");
        return verdict(
            CREDITED,
            format!("{count} of {count} selected tests ok: {ids}"),
        );
    }
    verdict(
        FAILURE,
        format!("every selected test ok, summary lines {lines}, status {status}"),
    )
}
