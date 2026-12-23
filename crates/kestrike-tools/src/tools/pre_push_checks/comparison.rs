//! Evidence from one completed contract or chaos library check. Each arm writes to an unlinked
//! file in its worktree. The hook reads the same descriptor after the leader exits.
//!
//! A [`Report`] holds what one arm printed: the validator's findings, or each case's name with its
//! [`Outcome`]. [`Report::refusals`] compares the tip's report with a base's. A finding the base lacks
//! refuses the row. A case that fails at the tip refuses the row unless the base's report holds the same
//! case as failed: a base pass makes the failure new, and a case the base ignored or did not run leaves
//! the comparison incomplete.
//!
//! A libtest report is complete when its first line declares a count of cases, the block of lines
//! behind it holds exactly that many outcomes under distinct names, and one summary line whose counts
//! equal those outcomes ends the text. The block holds whole outcome lines and libtest's notices of a
//! case that still runs, each for a case whose outcome follows. A case start with no verdict on its
//! line, and a case start or a notice behind the block, refuse the report.

use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek};
use std::os::unix::fs::OpenOptionsExt;
use std::path::Path;

use crate::hook::Check;
use crate::selector::{READ_BYTES, parse_summaries};
use crate::text::Text;

use super::super::selected::{listed, plain};

const NAMED_CASES: usize = 3;

pub(super) fn failed(data: &str) -> String {
    let summaries = match parse_summaries(&Text::from(data)) {
        Ok(summaries) => summaries,
        Err(error) => return format!("its output is no libtest report: {error}"),
    };
    let names: Vec<String> = summaries
        .iter()
        .flat_map(|(_, summary)| summary.failed_names())
        .map(|name| plain(name))
        .collect();
    if !names.is_empty() {
        format!("failed: {}", listed(&names, NAMED_CASES))
    } else if summaries.iter().all(|(_, summary)| summary.lines() == 0) {
        "its output holds no test summary".to_owned()
    } else {
        "its output names no failed case".to_owned()
    }
}

pub(super) fn capture(tree: &Path) -> io::Result<File> {
    let path = tree.join(".pre-push-output");
    let file = OpenOptions::new()
        .read(true)
        .write(true)
        .mode(0o600)
        .create_new(true)
        .open(&path)?;
    fs::remove_file(path)?;
    Ok(file)
}

/// One line of the contract validator: the ledger's path, the row, the rule and the whole detail.
#[derive(Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct Finding {
    path: &'static str,
    row: String,
    rule: String,
    message: String,
}

impl std::fmt::Display for Finding {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self {
            path,
            row,
            rule,
            message,
        } = self;
        write!(f, "{path}: {row}: {rule}: {message}")
    }
}

/// The verdict libtest prints for one case.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Passed,
    Failed,
    Ignored,
}

/// What one arm of a comparison printed, read whole.
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Report {
    Findings(BTreeSet<Finding>),
    /// Every case the arm ran or ignored, by name.
    Cases(BTreeMap<String, Outcome>),
}

impl Report {
    /// When the hook skips `check` at the base, it compares the tip's report with this empty one.
    pub(super) fn empty(check: Check) -> Self {
        match check {
            Check::Contract => Self::Findings(BTreeSet::new()),
            Check::Judges => Self::Cases(BTreeMap::new()),
            _ => unreachable!("only the two chaos rows compare outputs"),
        }
    }

    /// The count the hook prints for the arm: its findings, or its failing cases.
    pub(super) fn count(&self) -> usize {
        match self {
            Self::Findings(found) => found.len(),
            Self::Cases(cases) => cases
                .values()
                .filter(|outcome| **outcome == Outcome::Failed)
                .count(),
        }
    }

    /// The reasons this tip report refuses the row against `base`, the report of the same check at
    /// the ref's base. `new: ` starts a finding the base lacks and a failing case the base passed.
    /// `incomplete comparison: ` starts a failing case the base ignored or did not run, since
    /// neither is a base pass, and a pair of reports of two different checks.
    pub(super) fn refusals(&self, base: &Self) -> Vec<String> {
        match (self, base) {
            (Self::Findings(tip), Self::Findings(base)) => tip
                .difference(base)
                .map(|finding| format!("new: {finding}"))
                .collect(),
            (Self::Cases(tip), Self::Cases(base)) => tip
                .iter()
                .filter(|(_, outcome)| **outcome == Outcome::Failed)
                .filter_map(|(name, _)| match base.get(name) {
                    Some(Outcome::Failed) => None,
                    Some(Outcome::Passed) => Some(format!("new: {name}")),
                    Some(Outcome::Ignored) => Some(format!(
                        "incomplete comparison: the base ignored {name}, which fails at the tip"
                    )),
                    None => Some(format!(
                        "incomplete comparison: the base ran no case {name}, which fails at the tip"
                    )),
                })
                .collect(),
            _ => vec!["incomplete comparison: the tip and the base report different checks".into()],
        }
    }

    /// `standing` returns shared findings or shared failed case names in [`Report::refusals`]
    /// order.
    pub(super) fn standing(&self, base: &Self) -> Vec<String> {
        match (self, base) {
            (Self::Findings(tip), Self::Findings(base)) => {
                tip.intersection(base).map(Finding::to_string).collect()
            }
            (Self::Cases(tip), Self::Cases(base)) => tip
                .iter()
                .filter(|(name, outcome)| {
                    **outcome == Outcome::Failed && base.get(*name) == Some(&Outcome::Failed)
                })
                .map(|(name, _)| name.clone())
                .collect(),
            _ => Vec::new(),
        }
    }
}

/// `text` reads the whole output an arm wrote to `file`.
///
/// # Errors
///
/// `text` returns an error if rewinding or reading fails, the output exceeds [`READ_BYTES`]
/// bytes, or the output contains invalid UTF-8.
pub(super) fn text(mut file: File) -> Result<String, String> {
    file.rewind().map_err(|e| e.to_string())?;
    let mut data = String::new();
    file.take(READ_BYTES + 1)
        .read_to_string(&mut data)
        .map_err(|e| e.to_string())?;
    if data.len() as u64 > READ_BYTES {
        return Err("output exceeds the selector's byte limit".into());
    }
    Ok(data)
}

/// `report` judges `data`, the whole output of `check` as [`text`] read it, with the leader's exit
/// `code`.
///
/// # Errors
///
/// `report` propagates the errors of `findings` for `Check::Contract` and of `cases` for
/// `Check::Judges`.
pub(super) fn report(check: Check, data: &str, code: Option<i32>) -> Result<Report, String> {
    match check {
        Check::Contract => findings(data, code).map(Report::Findings),
        Check::Judges => cases(data, code).map(Report::Cases),
        _ => unreachable!("only the two chaos rows compare outputs"),
    }
}

fn findings(data: &str, code: Option<i32>) -> Result<BTreeSet<Finding>, String> {
    let mut found = BTreeSet::new();
    if data.is_empty() && code == Some(0) {
        return Ok(found);
    }
    if code != Some(1) || !data.ends_with('\n') {
        return Err(format!(
            "incomplete validator output or unexpected exit {code:?}"
        ));
    }
    for line in data.lines() {
        let mut fields = line.splitn(3, ": ");
        let (Some(row), Some(rule), Some(message)) = (fields.next(), fields.next(), fields.next())
        else {
            return Err("expected row: rule: detail".into());
        };
        if row.is_empty()
            || rule.is_empty()
            || message.is_empty()
            || !rule
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return Err("malformed validator finding".into());
        }
        let finding = Finding {
            path: "chaos/ledger.json",
            row: row.into(),
            rule: rule.into(),
            message: message.into(),
        };
        if !found.insert(finding) {
            return Err("indistinguishable validator findings".into());
        }
    }
    Ok(found)
}

/// The words libtest writes between the name of a case of that kind and ` ... `.
const KINDS: [&str; 3] = [" - should panic", " - compile fail", " - compile"];

/// The count of cases a libtest header line declares, written as libtest writes it.
fn declared(line: &str) -> Option<usize> {
    let (digits, noun) = line.strip_prefix("running ")?.split_once(' ')?;
    let count: usize = digits.parse().ok()?;
    (digits == count.to_string() && noun == if count == 1 { "test" } else { "tests" })
        .then_some(count)
}

/// The name and verdict of a whole outcome line, `test NAME ... VERDICT` with an optional `, ` and
/// reason behind the verdict.
fn outcome(line: &str) -> Option<(&str, Outcome)> {
    let (name, verdict) = line.strip_prefix("test ")?.split_once(" ... ")?;
    let name = KINDS
        .iter()
        .find_map(|kind| name.strip_suffix(kind))
        .unwrap_or(name);
    let outcome = match verdict.split_once(", ").map_or(verdict, |(word, _)| word) {
        "ok" => Outcome::Passed,
        "FAILED" => Outcome::Failed,
        "ignored" => Outcome::Ignored,
        _ => return None,
    };
    (!name.is_empty()).then_some((name, outcome))
}

/// The case libtest's notice names as still running after its warning time.
fn notice(line: &str) -> Option<&str> {
    let (name, rest) = line
        .strip_prefix("test ")?
        .split_once(" has been running for over ")?;
    let seconds = rest.strip_suffix(" seconds")?;
    (!name.is_empty() && !seconds.is_empty() && seconds.bytes().all(|b| b.is_ascii_digit()))
        .then_some(name)
}

/// Whether `line` starts a case as the summary reader reads one: `test `, a name, ` ...` and then
/// the line's end or a space.
fn starts_case(line: &str) -> bool {
    line.strip_prefix("test ").is_some_and(|rest| {
        rest.match_indices(" ...").any(|(at, dots)| {
            let behind = &rest[at + dots.len()..];
            at > 0 && (behind.is_empty() || behind.starts_with(' '))
        })
    })
}

fn cases(data: &str, code: Option<i32>) -> Result<BTreeMap<String, Outcome>, String> {
    let incomplete = || format!("incomplete case results or unexpected cargo exit {code:?}");
    let disagree = || String::from("case names disagree with the summary");
    let summaries = parse_summaries(&Text::from(data)).map_err(|e| e.to_string())?;
    let [(_, summary)] = summaries.as_slice() else {
        return Err("expected one libtest target".into());
    };
    let mut lines = data.lines().skip_while(|line| line.is_empty());
    let count = lines.next().and_then(declared).ok_or_else(incomplete)?;
    let mut found = BTreeMap::new();
    let (mut passed, mut failed, mut ignored) = (Vec::new(), Vec::new(), Vec::new());
    // The cases a notice names whose outcome has not followed.
    let mut running = BTreeSet::new();
    for line in lines.by_ref() {
        if line.is_empty() || line.starts_with("test result: ") {
            break;
        }
        if let Some((name, outcome)) = outcome(line) {
            running.remove(name);
            if found.insert(name.to_owned(), outcome).is_some() {
                return Err(disagree());
            }
            match outcome {
                Outcome::Passed => &mut passed,
                Outcome::Failed => &mut failed,
                Outcome::Ignored => &mut ignored,
            }
            .push(name);
        } else if let Some(name) = notice(line).filter(|name| !found.contains_key(*name)) {
            running.insert(name);
        } else {
            return Err(incomplete());
        }
    }
    if summary.lines() != 1 {
        return Err(incomplete());
    }
    // The summary reader records every outcome line of the text, so equal lists show that each
    // outcome stands in the block.
    for (names, count, held) in [
        (summary.ok(), summary.passed(), &passed),
        (summary.failed_names(), summary.failed(), &failed),
        (summary.ignored_names(), summary.ignored(), &ignored),
    ] {
        if *count != held.len().into() || !names.iter().eq(held.iter().copied()) {
            return Err(disagree());
        }
    }
    let expected = if failed.is_empty() { 0 } else { 101 };
    if count == 0
        || found.len() != count
        || !running.is_empty()
        || code != Some(expected)
        || !data.ends_with('\n')
        || lines.any(|line| starts_case(line.trim()) || notice(line.trim()).is_some())
        || !data
            .trim_end()
            .lines()
            .last()
            .is_some_and(|line| line.starts_with("test result: "))
    {
        return Err(incomplete());
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUMMARY: &str = "test result: FAILED. 2 passed; 1 failed; 1 ignored; 0 measured; 3 filtered out; finished in 61.02s\n";

    /// A run as libtest prints it: a blank line ahead of the header, a notice for a case that ran
    /// past the warning time, and the failure sections between the block and the summary.
    fn slow() -> String {
        format!(
            "\nrunning 4 tests\ntest a::quick ... ok\ntest a::slow has been running for over 60 seconds\n\
             test a::broken - should panic ... FAILED\ntest a::skipped ... ignored, needs a device\n\
             test a::slow ... ok\n\nfailures:\n\n---- a::broken stdout ----\nnote: test did not panic as expected\n\n\
             failures:\n    a::broken\n\n{SUMMARY}\n"
        )
    }

    fn outcomes(pairs: &[(&str, Outcome)]) -> BTreeMap<String, Outcome> {
        pairs
            .iter()
            .map(|(name, outcome)| ((*name).to_owned(), *outcome))
            .collect()
    }

    const INCOMPLETE: &str = "incomplete case results or unexpected cargo exit Some(101)";
    const DISAGREE: &str = "case names disagree with the summary";

    #[test]
    fn a_row_s_output_names_its_failed_cases_or_what_the_text_lacks() {
        let two = "running 3 tests\ntest a ... FAILED\ntest b ... ok\ntest c ... FAILED\ntest result: FAILED. 1 passed; 2 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        assert_eq!(failed(two), "failed: a, c");
        let second = two.replace("test a", "test d").replace("test c", "test e");
        assert_eq!(
            failed(&format!("{two}\n{second}")),
            "failed: a, c, d and 1 more"
        );
        assert_eq!(failed(&slow()), "failed: a::broken");
        assert_eq!(
            failed("test a ... FAILED\n"),
            "failed: a",
            "a name stands without a summary"
        );
        assert_eq!(
            failed("running 1 test\n"),
            "its output holds no test summary"
        );
        assert_eq!(failed(""), "its output holds no test summary");
        let passed = "running 1 test\ntest b ... ok\ntest result: ok. 1 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        assert_eq!(failed(passed), "its output names no failed case");
        assert_eq!(
            failed("running 1 test\nKilled\n"),
            "its output is no libtest report: cancel or timeout marker: 'Killed'"
        );
        assert_eq!(failed("test a\u{7}b ... FAILED\n"), "failed: 'a\\x07b'");
    }

    #[test]
    fn findings_keep_the_row_rule_and_complete_message_and_refuse_duplicates() {
        let data = "r1: rule: a: detail\nr2: rule: a: detail\nr1: other-rule: a: detail\nr1: rule: b: detail\n";
        let found = findings(data, Some(1)).unwrap();
        assert_eq!(found.len(), 4);
        assert!(found.contains(&Finding {
            path: "chaos/ledger.json",
            row: "r1".into(),
            rule: "rule".into(),
            message: "a: detail".into()
        }));
        for bad in [
            "r: rule: m\nr: rule: m\n",
            "r: rule: m",
            "r: : m\n",
            ": rule: m\n",
        ] {
            assert!(findings(bad, Some(1)).is_err(), "{bad:?}");
        }
        assert!(findings(data, Some(0)).is_err());
        assert!(findings("", Some(1)).is_err());
    }

    #[test]
    fn case_results_require_unique_names_counts_and_an_exit_matching_the_summary() {
        let log = "running 2 tests\ntest a ... ok\ntest b ... FAILED\ntest result: FAILED. 1 passed; 1 failed; 0 ignored; 0 measured; 0 filtered out; finished in 0.01s\n";
        assert_eq!(
            cases(log, Some(101)).unwrap(),
            outcomes(&[("a", Outcome::Passed), ("b", Outcome::Failed)])
        );
        for bad in [
            log.replace("test b", "test a"),
            log.replace("1 passed", "2 passed"),
            log.replace("running 2", "running 3"),
            log.replace("test b ... FAILED\n", ""),
            log[..log.find("test result:").unwrap()].to_owned(),
        ] {
            assert!(cases(&bad, Some(101)).is_err(), "{bad:?}");
        }
        assert!(cases(log, Some(1)).is_err());
        assert!(cases("", Some(0)).is_err());
    }

    #[test]
    fn a_complete_slow_run_keeps_every_outcome_past_its_progress_notice() {
        assert_eq!(
            cases(&slow(), Some(101)),
            Ok(outcomes(&[
                ("a::quick", Outcome::Passed),
                ("a::slow", Outcome::Passed),
                ("a::broken", Outcome::Failed),
                ("a::skipped", Outcome::Ignored),
            ]))
        );
    }

    #[test]
    fn an_unfinished_or_extra_case_start_refuses_the_run() {
        let slow = slow();
        let cut = |from: &str, to: &str| slow.replacen(from, to, 1);
        for (bad, reason) in [
            // The slow case's outcome never arrives; the header and the summary count three.
            (
                cut("test a::slow ... ok\n", "")
                    .replace("running 4", "running 3")
                    .replace("2 passed", "1 passed"),
                INCOMPLETE,
            ),
            // A case starts in the block and prints no verdict on its line.
            (
                cut("test a::slow ... ok\n", "test a::slow ... \nok\n"),
                INCOMPLETE,
            ),
            (
                cut(
                    "test a::quick ... ok\n",
                    "test a::quick ... ok\ntest a::fifth ...\n",
                ),
                INCOMPLETE,
            ),
            // A fifth case starts or is noticed behind the block of four outcomes.
            (
                cut("\nfailures:\n", "\ntest a::fifth ... \nfailures:\n"),
                INCOMPLETE,
            ),
            (
                cut("\nfailures:\n", "\n  test a::fifth ...\nfailures:\n"),
                INCOMPLETE,
            ),
            (
                cut(
                    "\nfailures:\n",
                    "\ntest a::fifth has been running for over 60 seconds\nfailures:\n",
                ),
                INCOMPLETE,
            ),
            // A notice follows its own case's outcome.
            (
                cut(
                    "test a::skipped",
                    "test a::quick has been running for over 60 seconds\ntest a::skipped",
                ),
                INCOMPLETE,
            ),
            // A fifth outcome stands behind the block, where the summary reader counts it.
            (
                cut("\nfailures:\n", "\ntest a::fifth ... ok\nfailures:\n"),
                DISAGREE,
            ),
            (
                cut("test a::slow ... ok\n", "test a::quick ... ok\n"),
                DISAGREE,
            ),
            (cut("running 4 tests", "running 04 tests"), INCOMPLETE),
            (cut("running 4 tests", "running 5 tests"), INCOMPLETE),
            (slow.trim_end().to_owned(), INCOMPLETE),
            (format!("{slow}trailing output\n"), INCOMPLETE),
        ] {
            assert_eq!(cases(&bad, Some(101)), Err(reason.to_owned()), "{bad:?}");
        }
        assert_eq!(
            cases(&slow[..slow.find("test result:").unwrap()], Some(101)),
            Err(INCOMPLETE.to_owned())
        );
        assert!(cases(&slow, Some(0)).is_err());
    }

    #[test]
    fn only_a_base_pass_makes_a_tip_failure_new_and_an_ignored_or_absent_base_case_is_incomplete() {
        use Outcome::{Failed, Ignored, Passed};
        let tip = Report::Cases(outcomes(&[
            ("fails", Failed),
            ("passes", Passed),
            ("skipped", Ignored),
        ]));
        let against = |base: &[(&str, Outcome)]| tip.refusals(&Report::Cases(outcomes(base)));
        assert_eq!(against(&[("fails", Passed)]), ["new: fails"]);
        assert_eq!(against(&[("fails", Failed)]), [""; 0]);
        assert_eq!(
            against(&[("fails", Ignored), ("passes", Failed)]),
            ["incomplete comparison: the base ignored fails, which fails at the tip"]
        );
        assert_eq!(
            against(&[("passes", Passed), ("skipped", Passed)]),
            ["incomplete comparison: the base ran no case fails, which fails at the tip"]
        );
        assert_eq!(tip.count(), 1);
        let finding = |row: &str| Finding {
            path: "chaos/ledger.json",
            row: row.into(),
            rule: "rule".into(),
            message: "detail".into(),
        };
        let both = Report::Findings(BTreeSet::from([finding("old"), finding("new")]));
        let old = Report::Findings(BTreeSet::from([finding("old")]));
        assert_eq!(
            both.refusals(&old),
            ["new: chaos/ledger.json: new: rule: detail"]
        );
        assert_eq!(old.refusals(&both), [""; 0]);
        assert_eq!(both.count(), 2);
        assert_eq!(
            tip.refusals(&old),
            ["incomplete comparison: the tip and the base report different checks"]
        );
        assert_eq!(
            both.standing(&old),
            ["chaos/ledger.json: old: rule: detail"]
        );
        assert_eq!(
            old.standing(&both),
            ["chaos/ledger.json: old: rule: detail"]
        );
        assert_eq!(
            both.standing(&both),
            [
                "chaos/ledger.json: new: rule: detail",
                "chaos/ledger.json: old: rule: detail"
            ]
        );
        let none = Report::Findings(BTreeSet::new());
        assert_eq!(both.standing(&none), [""; 0]);
        let cases = |base: &[(&str, Outcome)]| tip.standing(&Report::Cases(outcomes(base)));
        assert_eq!(
            cases(&[("fails", Failed), ("passes", Failed), ("skipped", Failed)]),
            ["fails"]
        );
        assert_eq!(cases(&[("fails", Passed)]), [""; 0]);
        assert_eq!(cases(&[("fails", Ignored)]), [""; 0]);
        assert_eq!(cases(&[("other", Failed)]), [""; 0]);
        assert_eq!(tip.standing(&old), [""; 0]);
    }
}
