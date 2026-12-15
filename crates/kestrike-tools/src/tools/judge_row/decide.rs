//! The decision of a run: one pure function over what the run captured and the row's selection.
//!
//! Invariant: a credit rests on an `ok` line for every selected test under the one summary line
//! of the selected target in a run that ended with status 0. Every other capture decides as a
//! mismatch, a tool failure or an incomplete run, and none as a credit. A mismatch rests on the
//! result lines of the selected tests alone, and its detail holds no text of another test.

use std::time::Duration;

use super::command::Selection;
use crate::selector::parse_summaries;
use crate::text::Text;

/// The limit of one run of a row's tests, build included, which the detail of a run stopped at
/// it names.
pub const LIMIT: Duration = Duration::from_secs(3_600);

/// The statuses of a command that was stopped ahead of its verdict: 124 of a supervisor's limit,
/// and 128 plus the number of SIGINT, SIGKILL and SIGTERM.
const STOPPED: [i32; 4] = [124, 130, 137, 143];

/// The words by which Cargo opens its report of a process that ended with another status than 0
/// or by a signal, ahead of the process's command line in backquotes.
const UNSUCCESSFUL: &str = "process didn't exit successfully: `";

/// What a run says of its row. Each outcome has one exit code and one word of a receipt.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// The run is complete and every selected test passed.
    Credited,
    /// The run is complete and a selected test failed or did not run.
    Mismatch,
    /// The run gave no verdict, or the toolchain differs from its pin.
    Failure,
    /// The run stopped ahead of a verdict.
    Incomplete,
}

impl Outcome {
    pub const fn exit(self) -> u8 {
        match self {
            Self::Credited => 0,
            Self::Mismatch => 1,
            Self::Failure => 2,
            Self::Incomplete => 3,
        }
    }

    pub const fn word(self) -> &'static str {
        match self {
            Self::Credited => "credited",
            Self::Mismatch => "mismatch",
            Self::Failure => "tool-failure",
            Self::Incomplete => "incomplete",
        }
    }
}

/// How the run of the row's tests ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ended {
    /// The command ended by itself: its exit status, or 128 plus the number of the signal that
    /// ended it.
    Status(i32),
    /// The judge stopped the command at its limit.
    Limit,
    /// The judge stopped at this signal, with the command where one ran.
    Signal(i32),
}

/// What a run leaves for the decision. `probe` is the first line the toolchain's probe printed at
/// status 0, else empty. `ended` is `None` where the test command did not start, as behind a
/// probe that differs from the pin.
#[derive(Debug, Default)]
pub struct Capture {
    pub probe: String,
    pub stdout: String,
    pub stderr: String,
    pub ended: Option<Ended>,
}

/// A run's outcome and the detail line of its receipt.
#[derive(Debug, PartialEq, Eq)]
pub struct Verdict {
    pub outcome: Outcome,
    pub detail: String,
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

/// The lines of standard output that libtest wrote itself: all but the lines from the first
/// `failures:` line up to the last, where the captured output of each failed test stands. A
/// failed test's own text is then no result line, summary line or stop marker of the run.
fn own_lines(stdout: &str) -> String {
    let lines: Vec<&str> = stdout.lines().collect();
    let listed = |line: &&str| *line == "failures:";
    let kept = match (
        lines.iter().position(listed),
        lines.iter().rposition(listed),
    ) {
        (Some(first), Some(last)) if first < last => [&lines[..first], &lines[last..]].concat(),
        _ => lines,
    };
    kept.join("\n")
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

/// The number of the signal by which, as Cargo reports on `stderr`, the test executable
/// `executable` ended: the `<n>` of `(signal: <n>, ...)` behind the backquoted command line of a
/// process that did not exit successfully, where the command's program is a file
/// `<executable>-<hash>` of sixteen hexadecimal digits, as Cargo names a test executable. A
/// report of another program, as of a compiler a signal ended, names no end of the row's tests.
fn signalled(stderr: &str, executable: &str) -> Option<u8> {
    stderr.lines().find_map(|line| {
        let report = line.trim_start().strip_prefix(UNSUCCESSFUL)?;
        let (ran, signal) = report.rsplit_once("` (signal: ")?;
        let program = ran.split(' ').next()?;
        let file = program.rsplit('/').next()?;
        let hash = file.strip_prefix(executable)?.strip_prefix('-')?;
        let hashed = hash.len() == 16 && hash.bytes().all(|digit| digit.is_ascii_hexdigit());
        let number = signal.split(',').next()?;
        hashed.then(|| number.parse().ok()).flatten()
    })
}

/// `decide` judges the capture of a run of `selection` under the toolchain pin `pin`. The first
/// rule that holds decides:
///
/// 1. A signal stopped the judge: incomplete.
/// 2. The probe failed or names another release than the pin: a tool failure.
/// 3. The limit passed, or the command's status is 124, 130, 137 or 143: incomplete.
/// 4. The command did not start, or the selection is empty: a tool failure.
/// 5. Cargo reports on standard error that SIGINT, SIGKILL or SIGTERM ended the target's test
///    executable, which as a status of that executable is 130, 137 or 143: incomplete. A report
///    of another signal is a crash of the executable and decides nothing here.
/// 6. The streams hold a stop marker or a summary line of another form, or no summary line under
///    the target's `Running` line: a tool failure.
/// 7. A selected test has a `FAILED` line: a mismatch, with the first line of the panic message
///    of each selected test that failed, in the selection's order.
/// 8. A selected test has no `ok` line: a mismatch.
/// 9. The status is 0 under one summary line: credited.
/// 10. Any other capture: a tool failure.
pub fn decide(selection: &Selection, pin: &str, capture: &Capture) -> Verdict {
    let verdict = |outcome, detail: String| Verdict { outcome, detail };
    let drift = (!pinned(&capture.probe, pin)).then(|| match capture.probe.as_str() {
        "" => format!("version drift: pinned {pin}, found nothing"),
        line => format!("version drift: pinned {pin}, found {line}"),
    });
    let tests = &selection.tests;
    let status = match (capture.ended, drift) {
        (Some(Ended::Signal(signal)), _) => {
            return verdict(Outcome::Incomplete, format!("stopped by signal {signal}"));
        }
        (_, Some(drift)) => return verdict(Outcome::Failure, drift),
        (Some(Ended::Limit), None) => {
            let limit = LIMIT.as_secs();
            return verdict(
                Outcome::Incomplete,
                format!("stopped at the limit of {limit} s"),
            );
        }
        (Some(Ended::Status(status)), None) if STOPPED.contains(&status) => {
            return verdict(Outcome::Incomplete, format!("stopped with status {status}"));
        }
        (Some(Ended::Status(status)), None) if !tests.is_empty() => status,
        _ => return verdict(Outcome::Failure, "no test of the row ran".to_owned()),
    };
    let target = selection.executable();
    if let Some(signal) = signalled(&capture.stderr, target)
        && STOPPED.contains(&(128 + i32::from(signal)))
    {
        return verdict(
            Outcome::Incomplete,
            format!("the test executable of {target} ended by signal {signal}"),
        );
    }
    // Cargo names the executable on standard error, and libtest prints its lines on standard
    // output, so the header stands ahead of the lines it names.
    let run = Text::from(format!(
        "{}\n{}",
        capture.stderr,
        own_lines(&capture.stdout)
    ));
    let Ok(summaries) = parse_summaries(&run) else {
        let refused = "its output holds a stop marker or a summary line of another form";
        return verdict(
            Outcome::Failure,
            format!("no complete run of {target}: {refused}"),
        );
    };
    let summary = summaries
        .iter()
        .find(|(name, summary)| name == target && summary.lines() > 0);
    let Some((_, summary)) = summary else {
        return verdict(Outcome::Failure, format!("no summary line for {target}"));
    };
    let failed: Vec<String> = tests
        .iter()
        .filter(|id| summary.failed_names().contains(id))
        .map(|id| format!("{id}: failed: {}", message(&capture.stdout, id)))
        .collect();
    if !failed.is_empty() {
        return verdict(Outcome::Mismatch, failed.join("; "));
    }
    if let Some(id) = tests.iter().find(|id| !summary.ok().contains(id)) {
        return verdict(Outcome::Mismatch, format!("{id}: not run"));
    }
    let (count, lines) = (tests.len(), summary.lines());
    if status == 0 && lines == 1 {
        let ids = tests.join(", ");
        return verdict(
            Outcome::Credited,
            format!("{count} of {count} selected tests ok: {ids}"),
        );
    }
    verdict(
        Outcome::Failure,
        format!("every selected test ok, summary lines {lines}, status {status}"),
    )
}
