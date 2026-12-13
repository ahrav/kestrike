//! Evidence from one completed contract check, receipt replay or chaos library check. Each arm writes
//! to an unlinked file in its worktree. The hook reads the same descriptor after the leader exits.
//!
//! A [`Report`] holds what one arm printed: the validator's findings, the replay's diagnostics, or
//! each case's name with its [`Outcome`]. [`Report::refusals`] compares the tip's report with a
//! base's. A finding the base lacks refuses the row. A replay diagnostic refuses the row unless the
//! base's report holds an equal one and every diagnostic of both reports states a judged result:
//! [`unjudged`] names the diagnostics of a receipt, a run or a tree the replay could not judge and
//! of a receipt whose judge ended with another exit than a verdict's, and
//! one of them in the tip's report or in the base's refuses the row ahead of the comparison. A case
//! that fails at the tip refuses the row unless the base's report holds the same
//! case as failed: a base pass makes the failure new, and a case the base ignored or did not run
//! leaves the comparison incomplete.
//!
//! A replay report is complete when the replay exits 0 with no output, or exits 1 with whole lines
//! that each start with the tool's name, `: ` and a nonempty diagnostic, no two of them equal, and
//! behind them the replay's completion record for their count as the last line. The replay writes
//! a scratch or start error to standard error and exits 1 with no output, a failed write of its
//! output ends it with exit 3 and a recorded signal with another status, so none of the three is
//! a complete report, and output that a write cut behind a whole line lacks the record.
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
use crate::tools::chaos_receipt_replay::{COMPLETE, NAME as REPLAY, completion};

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
    /// Each line of the receipt replay behind the tool's name, whole.
    Diagnostics(BTreeSet<String>),
    /// Every case the arm ran or ignored, by name.
    Cases(BTreeMap<String, Outcome>),
}

impl Report {
    /// When the hook skips the contract check or the judges' test at the base, it compares the tip's
    /// report with this empty one. The receipt replay has no such report: the hook replays each base
    /// or refuses the row.
    pub(super) fn empty(check: Check) -> Self {
        match check {
            Check::Contract => Self::Findings(BTreeSet::new()),
            Check::Judges => Self::Cases(BTreeMap::new()),
            _ => unreachable!("only the contract check and the judges' test compare with no base"),
        }
    }

    /// The count the hook prints for the arm: its findings, its diagnostics, or its failing cases.
    pub(super) fn count(&self) -> usize {
        match self {
            Self::Findings(found) => found.len(),
            Self::Diagnostics(lines) => lines.len(),
            Self::Cases(cases) => cases
                .values()
                .filter(|outcome| **outcome == Outcome::Failed)
                .count(),
        }
    }

    /// The reasons this tip report refuses the row against `base`, the report of the same check at
    /// the ref's base. `new: ` starts a finding or a replay diagnostic the base lacks and a failing
    /// case the base passed. `incomplete replay: ` starts a replay diagnostic of the tip for which
    /// [`unjudged`] holds, whatever the base's report holds, and `incomplete replay at the base: `
    /// one of the base that the tip's report lacks; where either report holds such a diagnostic,
    /// these are the only reasons. `incomplete comparison: ` starts a failing case the base ignored
    /// or did not run, since neither is a base pass, and a pair of reports of two different checks.
    pub(super) fn refusals(&self, base: &Self) -> Vec<String> {
        match (self, base) {
            (Self::Findings(tip), Self::Findings(base)) => tip
                .difference(base)
                .map(|finding| format!("new: {finding}"))
                .collect(),
            (Self::Diagnostics(tip), Self::Diagnostics(base)) => {
                let stopped: Vec<String> = tip
                    .iter()
                    .filter(|line| unjudged(line))
                    .map(|line| format!("incomplete replay: {line}"))
                    .chain(
                        base.difference(tip)
                            .filter(|line| unjudged(line))
                            .map(|line| format!("incomplete replay at the base: {line}")),
                    )
                    .collect();
                if !stopped.is_empty() {
                    return stopped;
                }
                tip.difference(base)
                    .map(|line| format!("new: {line}"))
                    .collect()
            }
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
/// `report` propagates the errors of `findings` for `Check::Contract`, of `diagnostics` for
/// `Check::Replay` and of `cases` for `Check::Judges`.
pub(super) fn report(check: Check, data: &str, code: Option<i32>) -> Result<Report, String> {
    match check {
        Check::Contract => findings(data, code).map(Report::Findings),
        Check::Replay => diagnostics(data, code).map(Report::Diagnostics),
        Check::Judges => cases(data, code).map(Report::Cases),
        _ => unreachable!("only the three chaos rows compare outputs"),
    }
}

/// The words by which the replay says that it judged no receipt: of the whole tree, where it could
/// read no project, ledger or `chaos/` or list no receipt or run, and of one receipt or run, where
/// it could not replay the receipt, its judge wrote no receipt to compare with, or it could not
/// read the run's record.
const UNJUDGED_TREE: [&str; 2] = [
    "cannot read chaos/project.yaml, chaos/ledger.json or chaos/: ",
    "cannot list the receipts or the runs: ",
];
const UNJUDGED_RECORD: [&str; 3] = [
    " cannot be replayed: ",
    " has no receipt of its judge to compare with on ",
    " cannot be read: ",
];

/// The words on each side of a judge's exit status in a replay diagnostic: of a stored receipt
/// that differs from the one its judge wrote, and of a written outcome that is not the exit's.
const JUDGE_EXIT: [(&str, &str); 2] = [
    ("; the judge exits ", " with "),
    (": its judge exits ", " and writes the outcome "),
];

/// The exits with which a judge gives a verdict: held, broken and invalid. Every other status is
/// of a judge that decided nothing: 3, the exit of the outcome `incomplete`, as where the judge
/// could not read an evidence file, and the status of a judge that a signal or a fault ended.
const VERDICT_EXITS: [&str; 3] = ["0", "1", "2"];

/// `undecided` holds for a replay diagnostic that states a judge's exit outside
/// [`VERDICT_EXITS`]. The judge may have written its receipt before it ended, so the diagnostic
/// reads like a judged one and names the fields of a receipt no verdict stands behind. Each
/// place where the line holds the first words of [`JUDGE_EXIT`] is read, so a path or a judge's
/// quoted output that holds them beside a verdict's exit hides no later exit.
fn undecided(line: &str) -> bool {
    JUDGE_EXIT.iter().any(|(ahead, behind)| {
        line.match_indices(ahead).any(|(at, _)| {
            let status = &line[at + ahead.len()..];
            !VERDICT_EXITS.iter().any(|exit| {
                status
                    .strip_prefix(exit)
                    .is_some_and(|rest| rest.starts_with(behind))
            })
        })
    })
}

/// `unjudged` holds for a replay diagnostic that states no judged result: one that starts with a
/// sentence of [`UNJUDGED_TREE`] or holds one of [`UNJUDGED_RECORD`], and one for which
/// [`undecided`] holds. The cause can lie in the
/// replay's host, its image or its scratch tree, where it shows equally at the tip and at the base,
/// so an equal diagnostic at the base is no evidence that the tip's receipt is as it was. A judged
/// diagnostic whose path or quoted judge output holds one of those sentences reads as unjudged too.
pub(super) fn unjudged(line: &str) -> bool {
    UNJUDGED_TREE.iter().any(|words| line.starts_with(words))
        || UNJUDGED_RECORD.iter().any(|words| line.contains(words))
        || undecided(line)
}

/// `diagnostics` reads `data`, the replay's whole standard output, with the replay's exit `code`.
///
/// # Errors
///
/// `diagnostics` refuses output beside an exit other than 1, an exit other than 0 beside no
/// output, a final line without its line feed, a line ahead of the last that does not start with
/// the tool's name and `: `, holds nothing behind them or starts as a completion record does, two
/// equal lines, and a last line other than the completion record for the count of the lines ahead
/// of it, which is one or more.
fn diagnostics(data: &str, code: Option<i32>) -> Result<BTreeSet<String>, String> {
    let mut found = BTreeSet::new();
    if data.is_empty() && code == Some(0) {
        return Ok(found);
    }
    let Some(lines) = data.strip_suffix('\n').filter(|_| code == Some(1)) else {
        return Err(format!(
            "incomplete replay output or unexpected exit {code:?}"
        ));
    };
    let (lines, record) = lines.rsplit_once('\n').unwrap_or(("", lines));
    for line in lines.split('\n').filter(|_| !lines.is_empty()) {
        let diagnostic = line
            .strip_prefix(REPLAY)
            .and_then(|rest| rest.strip_prefix(": "))
            .filter(|diagnostic| !diagnostic.is_empty() && !diagnostic.starts_with(COMPLETE))
            .ok_or("expected chaos-receipt-replay: diagnostic")?;
        if !found.insert(diagnostic.to_owned()) {
            return Err("indistinguishable replay diagnostics".into());
        }
    }
    if found.is_empty() || completion(found.len()).strip_suffix('\n') != Some(record) {
        return Err(format!(
            "incomplete replay output: the last line is no completion record for the {} \
             diagnostics ahead of it",
            found.len()
        ));
    }
    Ok(found)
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

    const STALE: &str = "chaos/receipts/run/row.json differs in key.judge from the receipt its \
                         judge writes on chaos/runs/run; the judge exits 0 with 'row: held'";

    fn replayed(lines: &[&str]) -> Report {
        let mut data: String = lines
            .iter()
            .map(|line| format!("chaos-receipt-replay: {line}\n"))
            .collect();
        if !lines.is_empty() {
            data.push_str(&completion(lines.len()));
        }
        report(Check::Replay, &data, Some(i32::from(!lines.is_empty()))).unwrap()
    }

    fn unrecorded(count: usize) -> Result<BTreeSet<String>, String> {
        Err(format!(
            "incomplete replay output: the last line is no completion record for the {count} \
             diagnostics ahead of it"
        ))
    }

    #[test]
    fn a_replay_report_is_whole_named_lines_beside_exit_1_or_nothing_beside_exit_0() {
        let other =
            "chaos/runs/run/run.json has system_build None, not 64 lowercase hexadecimal digits";
        let lines = format!("chaos-receipt-replay: {STALE}\nchaos-receipt-replay: {other}\n");
        assert_eq!(
            completion(2),
            "chaos-receipt-replay: replay complete, diagnostics: 2\n"
        );
        let data = format!("{lines}{}", completion(2));
        assert_eq!(
            diagnostics(&data, Some(1)),
            Ok(BTreeSet::from([STALE.to_owned(), other.to_owned()]))
        );
        assert_eq!(diagnostics("", Some(0)), Ok(BTreeSet::new()));
        let incomplete = |code: Option<i32>| {
            Err(format!(
                "incomplete replay output or unexpected exit {code:?}"
            ))
        };
        // A scratch error leaves no output beside exit 1, a failed write exits 3, and a recorded
        // signal exits 128 + n.
        for code in [Some(1), Some(2), Some(3), Some(143), Some(-9), None] {
            assert_eq!(diagnostics("", code), incomplete(code));
        }
        for code in [Some(0), Some(2), Some(3), Some(143), Some(-9), None] {
            assert_eq!(diagnostics(&data, code), incomplete(code));
        }
        assert_eq!(
            diagnostics(data.trim_end_matches('\n'), Some(1)),
            incomplete(Some(1))
        );
        for bad in [
            format!("{data}\n"),
            format!("{lines}chaos-receipt-replay: \n{}", completion(3)),
            format!("{lines}chaos-receipt-replay:{STALE}\n{}", completion(3)),
            format!("{lines}{STALE}\n{}", completion(3)),
            format!("warning: a line of another program\n{data}"),
            format!("{lines}{}{}", completion(2), completion(3)),
        ] {
            assert_eq!(
                diagnostics(&bad, Some(1)),
                Err("expected chaos-receipt-replay: diagnostic".to_owned()),
                "{bad:?}"
            );
        }
        assert_eq!(
            diagnostics(
                &format!("{lines}chaos-receipt-replay: {STALE}\n{}", completion(3)),
                Some(1)
            ),
            Err("indistinguishable replay diagnostics".to_owned())
        );
    }

    #[test]
    fn replay_output_without_the_record_of_its_count_as_the_last_line_is_incomplete() {
        let other =
            "chaos/runs/run/run.json has system_build None, not 64 lowercase hexadecimal digits";
        let first = format!("chaos-receipt-replay: {STALE}\n");
        let lines = format!("{first}chaos-receipt-replay: {other}\n");
        // A write that fails behind a whole line leaves whole diagnostics and no record. The
        // replay then exits 3, and the lines are no complete report beside exit 1 either.
        assert_eq!(diagnostics(&lines, Some(1)), unrecorded(1));
        assert_eq!(diagnostics(&first, Some(1)), unrecorded(0));
        for code in [Some(1), Some(3)] {
            assert!(report(Check::Replay, &lines, code).is_err(), "{code:?}");
            assert!(report(Check::Replay, &first, code).is_err(), "{code:?}");
        }
        let record = |count: &str| format!("chaos-receipt-replay: {COMPLETE}{count}\n");
        for count in ["1", "3", "02", "+2", "2 ", " 2", "", "two"] {
            assert_eq!(
                diagnostics(&format!("{lines}{}", record(count)), Some(1)),
                unrecorded(2),
                "{count:?}"
            );
        }
        assert_eq!(diagnostics(&completion(0), Some(1)), unrecorded(0));
        assert_eq!(diagnostics(&completion(1), Some(1)), unrecorded(0));
        assert!(diagnostics(&completion(0), Some(0)).is_err());
    }

    #[test]
    fn a_replay_diagnostic_passes_only_where_it_is_judged_and_the_base_holds_an_equal_one() {
        let moved = STALE.replace("run/row.json", "run/other.json");
        let changed = STALE.replace("key.judge", "key.detail, key.judge");
        let base = replayed(&[STALE]);
        assert_eq!(replayed(&[STALE]).refusals(&base), [""; 0]);
        assert_eq!(replayed(&[]).refusals(&base), [""; 0]);
        // One diagnostic at each arm: the count stays and the receipt or its difference is new.
        assert_eq!(
            replayed(&[&moved]).refusals(&base),
            [format!("new: {moved}")]
        );
        assert_eq!(
            replayed(&[&changed]).refusals(&base),
            [format!("new: {changed}")]
        );
        assert_eq!(
            replayed(&[STALE]).refusals(&replayed(&[])),
            [format!("new: {STALE}")]
        );
        assert_eq!(replayed(&[STALE, &moved]).count(), 2);
        assert_eq!(
            replayed(&[STALE]).refusals(&Report::empty(Check::Contract)),
            ["incomplete comparison: the tip and the base report different checks"]
        );
    }

    #[test]
    fn a_diagnostic_of_a_base_the_replay_did_not_judge_refuses_a_clean_or_inherited_tip() {
        let unread = "chaos/runs/run/run.json cannot be read: expected a value at byte 0";
        let unlisted = "cannot list the receipts or the runs: chaos/receipts: Permission denied \
                        (os error 13)";
        let at_base = |line: &str| format!("incomplete replay at the base: {line}");
        let base = replayed(&[unread, STALE]);
        assert_eq!(replayed(&[]).refusals(&base), [at_base(unread)]);
        assert_eq!(replayed(&[STALE]).refusals(&base), [at_base(unread)]);
        // No comparison is made: the tip's line that the base lacks is not named as new.
        let moved = STALE.replace("run/row.json", "run/other.json");
        assert_eq!(replayed(&[&moved]).refusals(&base), [at_base(unread)]);
        // A line both arms hold is named once, at the tip, and each arm's own line is named.
        assert_eq!(
            replayed(&[unread, unlisted, &moved]).refusals(&replayed(&[unread])),
            [
                format!("incomplete replay: {unlisted}"),
                format!("incomplete replay: {unread}")
            ]
        );
        assert_eq!(
            replayed(&[unlisted]).refusals(&base),
            [format!("incomplete replay: {unlisted}"), at_base(unread)]
        );
    }

    #[test]
    fn a_diagnostic_of_a_receipt_the_replay_did_not_judge_refuses_beside_an_equal_one_at_the_base()
    {
        let unjudged_lines = [
            "cannot read chaos/project.yaml, chaos/ledger.json or chaos/: chaos/ledger.json: \
             No such file or directory (os error 2)",
            "cannot list the receipts or the runs: chaos/receipts: Permission denied (os error 13)",
            "chaos/receipts/run/row.json cannot be replayed: the judge ran past 600 seconds",
            "chaos/receipts/run/row.json has no receipt of its judge to compare with on \
             chaos/runs/run: No such file or directory (os error 2); the judge exits 2 with 'row: \
             cannot read the judge: ValueError: the judge was not built from the sources its tree \
             holds'",
            "chaos/runs/run/run.json cannot be read: No such file or directory (os error 2)",
            // A judge that wrote a receipt and gave no verdict: the outcome incomplete at exit
            // 3, a signal behind the receipt, and a status of no outcome.
            "chaos/receipts/run/row.json: its judge exits 3 and gives no verdict on chaos/runs/run",
            "chaos/receipts/run/row.json: its judge exits -9 and gives no verdict on chaos/runs/run",
            "chaos/receipts/run/row.json: its judge exits 7 and gives no verdict on chaos/runs/run",
            "chaos/receipts/run/row.json differs in key.detail, key.outcome from the receipt its \
             judge writes on chaos/runs/run; the judge exits 3 with 'row: incomplete: an evidence \
             file could not be read for the receipt's digest: Input/output error'",
            "chaos/receipts/run/row.json: its judge exits -9 and writes the outcome 'held' on \
             chaos/runs/run, which is not the outcome of that exit",
            "chaos/receipts/run/row.json: its judge exits 3 and writes the outcome 'held' on \
             chaos/runs/run, which is not the outcome of that exit",
            "chaos/receipts/run/row.json differs in key.judge from the receipt its judge writes \
             on chaos/runs/run; the judge exits 10 with ''",
            "chaos/receipts/run/row.json differs in key.judge from the receipt its judge writes \
             on chaos/runs/run; the judge exits  with ''",
            // A verdict's exit in the receipt's path hides no later exit.
            "chaos/receipts/; the judge exits 0 with /row.json differs in key.judge from the \
             receipt its judge writes on chaos/runs/run; the judge exits 3 with ''",
        ];
        for line in unjudged_lines {
            assert!(unjudged(line), "{line}");
            let both = replayed(&[line, STALE]);
            assert_eq!(both.refusals(&both), [format!("incomplete replay: {line}")]);
        }
        for line in [
            STALE,
            "chaos/project.yaml has no out_of_scope list or an empty one",
            "chaos/runs/run/run.json has system_build None, not 64 lowercase hexadecimal digits",
            "chaos/receipts/run/row.json: its judge exits 0 and writes the outcome 'broken' on \
             chaos/runs/run, which is not the outcome of that exit",
            "chaos/receipts/run/row.json is broken and its detail holds no rule text the row \
             expects of a control: 'rule'",
            "chaos/receipts/cannot read chaos/project.yaml, chaos/ledger.json or chaos/: differs",
            "chaos/receipts/run/row.json differs in key.detail from the receipt its judge writes \
             on chaos/runs/run; the judge exits 1 with 'row: broken: d'",
            "chaos/receipts/run/row.json differs in key.detail from the receipt its judge writes \
             on chaos/runs/run; the judge exits 2 with 'row: invalid: d'",
            "chaos/receipts/run/row.json: its judge exits 2 and writes the outcome 'held' on \
             chaos/runs/run, which is not the outcome of that exit",
        ] {
            assert!(!unjudged(line), "{line}");
        }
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
    }
}
