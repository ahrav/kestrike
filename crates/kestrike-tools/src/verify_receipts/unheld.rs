//! `lane-read unheld` and the workspace receipt's credit read a list of cases of the lane script
//! and the output of the cases' run through these functions: one parse of a list by its name, one
//! reading of a case's line and one count of a passing line serve `MOUNT_CASE` with `unheld.txt`
//! and `LAB_CASES` with `lab-test.txt`.

use crate::classes::compiled;

/// The lane script's path from the checkout's top.
pub const LANE_SCRIPT: &str = "scripts/rust-lane.sh";

/// The lane script's list of the cases that mount, which the lane runs outside the hold.
pub const MOUNT_CASE: &str = "MOUNT_CASE";

/// The lane script's list of the owner binary's lab cases, which the lane runs in its lab step.
#[cfg(any(test, target_os = "linux"))]
pub const LAB_CASES: &str = "LAB_CASES";

/// `listed_cases` preserves the declaration order of the list `name`. It accepts `<name>=<case>`
/// and the lines between `<name>=(` and `)`, each two spaces and a case. It returns `None` where
/// `script` holds neither form.
#[must_use]
pub fn listed_cases<'s>(script: &'s str, name: &str) -> Option<Vec<&'s str>> {
    let form = format!(
        r"(?m)^{}=(?:([^\s()]+)|\(\n((?:  [^\s()]+\n)+)\))$",
        regex::escape(name)
    );
    let declared = compiled(&form).captures(script)?;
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
