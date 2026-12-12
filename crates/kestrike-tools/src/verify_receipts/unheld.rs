//! `lane-read unheld` and the workspace receipt's credit read `MOUNT_CASE` and `unheld.txt`
//! through these functions: one parse of the list, one reading of a case's line and one count of
//! a passing line serve both.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes::compiled;

/// The lane script's path from the checkout's top.
pub const LANE_SCRIPT: &str = "scripts/rust-lane.sh";

static MOUNT_CASE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"(?m)^MOUNT_CASE=(?:([^\s()]+)|\(\n((?:  [^\s()]+\n)+)\))$"));

/// `mount_cases` preserves `MOUNT_CASE` declaration order. It accepts `MOUNT_CASE=<case>` and
/// the lines between `MOUNT_CASE=(` and `)`, each two spaces and a case. It returns `None` where
/// `script` holds neither form.
#[must_use]
pub fn mount_cases(script: &str) -> Option<Vec<&str>> {
    let declared = MOUNT_CASE.captures(script)?;
    match (declared.get(1), declared.get(2)) {
        (Some(word), _) => Some(vec![word.as_str()]),
        (None, Some(lines)) => Some(lines.as_str().lines().map(str::trim_start).collect()),
        (None, None) => None,
    }
}

/// `repeated` returns the case whose second occurrence comes first.
#[must_use]
pub fn repeated<'c>(cases: &[&'c str]) -> Option<&'c str> {
    (cases.iter().enumerate())
        .find(|(at, case)| cases[..*at].contains(case))
        .map(|(_, case)| *case)
}

/// `case_lines` returns each line of `output` that the selection judge's `STARTED` matches, the
/// test harness's line for a case in any outcome, without its leading `test `. A line ends at a
/// line feed or at the end of `output`.
pub fn case_lines(output: &str) -> impl Iterator<Item = &str> {
    (output.split('\n'))
        .filter(|line| crate::selector::STARTED.is_match(line))
        .map(|line| &line["test ".len()..])
}

/// `stands_once` returns whether exactly one line of `output` equals `line`. A line ends at a line
/// feed or at the end of `output`.
#[must_use]
pub fn stands_once(output: &str, line: &str) -> bool {
    output.split('\n').filter(|held| *held == line).count() == 1
}

/// `passed_once` returns whether `output` holds `test <case> ... ok`, the test harness's line
/// for a passing `case`, exactly once.
#[must_use]
pub fn passed_once(output: &str, case: &str) -> bool {
    stands_once(output, &format!("test {case} ... ok"))
}
