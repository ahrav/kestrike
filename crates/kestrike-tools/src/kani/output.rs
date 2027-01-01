//! A batch's terse parallel `cargo kani` output credits a harness only from one complete result
//! whose five lines match the harness's declaration, inside a run whose header names the identified
//! Kani and the CBMC its release bundles, whose every harness starts once and reports once, and which
//! ends with its summary and its one `Complete` line and exit code 0.
//!
//! The output splits into lines at the breaks `str.splitlines` takes, and each line loses the white
//! space `str.strip` removes before a pattern reads it. A thread is the text of its digits, so
//! `Thread 01:` and `Thread 1:` name two threads. Each count is 1 to 18 ASCII digits and fits a `u64`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::LazyLock;

use regex::Regex;

use super::{Declaration, Harness, compared};
use crate::classes::{NONSPACE, SPACE, compiled};
use crate::genmc::refusal::{Code, Error, Refusal, single};
use crate::json::{Integer, Object, Value};
use crate::python::{DIGIT, repr};
use crate::text::{Text, strip_str};

static START: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"^Thread ({}+): Checking harness ({NONSPACE}+)\.\.\.$",
        *DIGIT
    ))
});
static RESULT: LazyLock<Regex> = LazyLock::new(|| compiled(&format!(r"^Thread ({}+):$", *DIGIT)));
static COMPLETE: LazyLock<Regex> = LazyLock::new(|| compiled(&format!("^Complete{SPACE}*-")));
// `\n?$` accepts a final line feed where a Python `$` does.
static VERDICT: LazyLock<Regex> = LazyLock::new(|| compiled(r"^VERIFICATION:- SUCCESSFUL\n?$"));
static TIME: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"^Verification Time: ([0-9]{1,12}(?:\.[0-9]{1,30})?)s\n?$"));
/// The line behind a failed check's description, which states where the check stands.
static PLACE: LazyLock<Regex> =
    LazyLock::new(|| compiled(r#"\A File: ".*", line [0-9]+, in .+\z"#));

/// What stands ahead of the description of a failed check in a harness's result.
pub const FAILED_CHECK: &str = "Failed Checks: ";

const COUNT: &str = "([0-9]{1,18})";
const NONZERO: &str = "([1-9][0-9]{0,17})";
const SUMMARY: &str = "Manual Harness Summary:";
const RESULT_LINES: &str = "result lines; a credited result is exactly VERIFICATION RESULT:, \
     its check summary, its cover summary, VERIFICATION:- SUCCESSFUL and Verification Time";

/// The counts of one credited harness. `covers` is the declared cover count, which the result
/// satisfied in full; `seconds` is the double nearest the result's decimal time.
#[derive(Clone, Debug, PartialEq)]
pub struct HarnessResult {
    pub checks: u64,
    pub unreachable: u64,
    pub covers: Integer,
    pub seconds: f64,
}

impl HarnessResult {
    pub fn to_value(&self) -> Value {
        let mut member = Object::new();
        member.insert("checks", Value::Integer(Integer::from(self.checks)));
        member.insert("covers", Value::Integer(self.covers.clone()));
        member.insert("seconds", Value::Float(self.seconds));
        member.insert(
            "unreachable",
            Value::Integer(Integer::from(self.unreachable)),
        );
        Value::Object(member)
    }
}

pub fn cbmc_versions<'a>(lines: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    lines
        .into_iter()
        .filter_map(|raw| strip_str(raw).strip_prefix("CBMC "))
        .map(str::to_owned)
        .collect()
}

/// The harness results of one output. `found` holds each result's lines by harness name and
/// `started` every started name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Blocks {
    pub found: BTreeMap<String, Vec<String>>,
    pub started: BTreeSet<String>,
    pub unclaimed: Vec<String>,
}

/// `blocks` pairs each `Thread N:` opening with the harness last started on thread `N` and gives
/// that harness the subsequent non-empty lines. A `Verification Time:` line closes the result after
/// inclusion; a new start or result opening closes it before inclusion.
///
/// # Errors
///
/// `blocks` returns a tool failure when an opening lacks a started harness on its thread or a harness
/// reports two results. After scanning the text, `blocks` reports all names started more than once
/// in sorted order.
pub fn blocks(text: &str) -> Result<Blocks, Refusal> {
    let mut running: BTreeMap<&str, &str> = BTreeMap::new();
    let mut found: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut starts: BTreeMap<String, usize> = BTreeMap::new();
    let mut unclaimed = Vec::new();
    let mut current: Option<String> = None;
    for raw in split_lines(text) {
        let line = strip_str(raw);
        if let Some(start) = START.captures(line) {
            let (Some(thread), Some(name)) = (start.get(1), start.get(2)) else {
                unreachable!("both groups of START take part in every match");
            };
            let count = starts.entry(name.as_str().to_owned()).or_default();
            *count = count.saturating_add(1);
            running.insert(thread.as_str(), name.as_str());
            current = None;
        } else if let Some(result) = RESULT.captures(line) {
            let thread = result.get(1).map_or("", |thread| thread.as_str());
            let Some(name) = running.remove(thread) else {
                return Err(tool_failure(format!(
                    "thread {thread} reports a result for no started harness"
                )));
            };
            if found.contains_key(name) {
                return Err(tool_failure(format!("{name} reports two results")));
            }
            found.insert(name.to_owned(), Vec::new());
            current = Some(name.to_owned());
        } else if current.is_some() && !line.is_empty() {
            if let Some(lines) = current.as_ref().and_then(|name| found.get_mut(name)) {
                lines.push(line.to_owned());
            }
            if line.starts_with("Verification Time:") {
                current = None;
            }
        } else if !line.is_empty() && !starts.is_empty() {
            unclaimed.push(line.to_owned());
        }
    }
    let repeated: Vec<&str> = starts
        .iter()
        .filter(|&(_, &count)| count > 1)
        .map(|(name, _)| name.as_str())
        .collect();
    if !repeated.is_empty() {
        return Err(tool_failure(format!(
            "harnesses {} start more than once",
            listed(repeated)
        )));
    }
    Ok(Blocks {
        found,
        started: starts.into_keys().collect(),
        unclaimed,
    })
}
/// `summary_patterns` gives the two patterns of a `** A of B LABEL` line: the single-spaced shape
/// that marks a line as a summary, and the whole line a summary must match.
fn summary_patterns(label: &str) -> (Regex, Regex) {
    let label = regex::escape(label);
    let status = format!(
        r"(?: \((?:{NONZERO} undetermined|{NONZERO} unreachable|{NONZERO} undetermined,{NONZERO} unreachable)\))?"
    );
    (
        compiled(&format!(r"^\*\* {NONSPACE}+ of {NONSPACE}+ {label}")),
        compiled(&format!(r"\A\*\* {COUNT} of {COUNT} {label}{status}\z")),
    )
}

static CHECK_SUMMARY: LazyLock<(Regex, Regex)> = LazyLock::new(|| summary_patterns("failed"));
static COVER_SUMMARY: LazyLock<(Regex, Regex)> =
    LazyLock::new(|| summary_patterns("cover properties satisfied"));

/// `summaries` returns `[A, B, undetermined, unreachable]` for each `** A of B LABEL` line, in input
/// order.
///
/// # Errors
///
/// `summaries` returns a tool failure when a line starts with the single-spaced `** A of B LABEL`
/// pattern but fails to match the full summary format, or when `A + undetermined + unreachable > B`.
pub fn summaries(
    lines: &[String],
    label: &str,
    name: &str,
    what: &str,
) -> Result<Vec<[u64; 4]>, Refusal> {
    let other;
    let (shaped, whole) = match label {
        "failed" => &*CHECK_SUMMARY,
        "cover properties satisfied" => &*COVER_SUMMARY,
        label => {
            other = summary_patterns(label);
            &other
        }
    };
    let mut records = Vec::new();
    for line in lines {
        if !shaped.is_match(line) {
            continue;
        }
        let Some(found) = whole.captures(line) else {
            return Err(tool_failure(format!(
                "{name} prints a malformed {what} line: {}",
                Text::from(head(line)).repr()
            )));
        };
        let [
            first,
            total,
            undetermined,
            unreachable,
            both_undetermined,
            both_unreachable,
        ] = std::array::from_fn(|group| {
            found.get(group + 1).map_or(0, |digits| {
                digits
                    .as_str()
                    .parse::<u64>()
                    .expect("a group of at most 18 ASCII digits fits u64")
            })
        });
        let record = [
            first,
            total,
            undetermined + both_undetermined,
            unreachable + both_unreachable,
        ];
        if record[0] + record[2] + record[3] > total {
            return Err(tool_failure(format!(
                "{name} prints a {what} line whose counts exceed its total: {}",
                Text::from(head(line)).repr()
            )));
        }
        records.push(record);
    }
    Ok(records)
}

/// `judge_harness` returns the verification counts when the result is complete and matches
/// `declared`.
///
/// # Errors
///
/// `judge_harness` first propagates any check-summary error from `summaries`. It then tests, in
/// order: a check-summary count other than one (tool failure), a failed check (mismatch), no check
/// (tool failure), an undetermined check (mismatch), every check unreachable (tool failure), a
/// cover-summary error from `summaries` (tool failure), a cover-summary count other than one or a
/// record other than `[declared.covers, declared.covers, 0, 0]` (mismatch), a count of
/// `VERIFICATION:- SUCCESSFUL` or `Verification Time` lines other than one (tool failure), an
/// unreachable count that differs from `declared.unreachable` (mismatch), and extra result lines
/// (tool failure).
pub fn judge_harness(
    name: &str,
    declared: &Harness,
    lines: &[String],
) -> Result<HarnessResult, Refusal> {
    let checks = summaries(lines, "failed", name, "check summary")?;
    let &[[failed, total, undetermined, unreachable]] = checks.as_slice() else {
        return Err(tool_failure(format!(
            "{name} prints {} check summary lines",
            checks.len()
        )));
    };
    if failed != 0 {
        return Err(mismatch(format!("{name} fails {failed} of {total} checks")));
    }
    if total == 0 {
        return Err(tool_failure(format!("{name} checked no property")));
    }
    if undetermined != 0 {
        return Err(mismatch(format!(
            "{name} leaves {undetermined} of {total} checks undetermined"
        )));
    }
    if unreachable == total {
        return Err(tool_failure(format!(
            "{name} reaches none of its {total} checks"
        )));
    }
    let covers = summaries(lines, "cover properties satisfied", name, "cover summary")?;
    let wanted = &declared.covers;
    let satisfied = match covers.as_slice() {
        &[one] => one,
        _ => [0; 4],
    };
    let full = Integer::from(satisfied[0]) == *wanted
        && Integer::from(satisfied[1]) == *wanted
        && satisfied[2..] == [0, 0];
    if covers.len() != 1 || !full {
        let status = if satisfied[2..] == [0, 0] {
            String::new()
        } else {
            format!(
                " ({} undetermined, {} unreachable)",
                satisfied[2], satisfied[3]
            )
        };
        return Err(mismatch(format!(
            "{name} satisfies {} of {} covers{status}, declared {wanted}",
            satisfied[0], satisfied[1]
        )));
    }
    single(lines, &VERDICT, name, "VERIFICATION:- SUCCESSFUL")?;
    let time = single(lines, &TIME, name, "Verification Time")?;
    let seconds = time.get(1).map_or("", |seconds| seconds.as_str());
    if Integer::from(unreachable) != declared.unreachable {
        return Err(mismatch(format!(
            "{name} reports {unreachable} unreachable checks, declared {}",
            declared.unreachable
        )));
    }
    if lines.len() != 5 || lines[0] != "VERIFICATION RESULT:" {
        return Err(tool_failure(format!(
            "{name} prints {} {RESULT_LINES}",
            lines.len()
        )));
    }
    Ok(HarnessResult {
        checks: total,
        unreachable,
        covers: wanted.clone(),
        seconds: seconds
            .parse()
            .expect("a decimal of ASCII digits with at most one point parses as f64"),
    })
}
/// `exit_status` returns the numeric value of `data` if trimming spaces, tabs, carriage returns and
/// line feeds leaves 1 to 3 ASCII digits; otherwise it returns `None`.
pub fn exit_status(data: &[u8]) -> Option<u64> {
    let outside = |byte: &u8| matches!(byte, b' ' | b'\t' | b'\r' | b'\n');
    let start = data.iter().position(|byte| !outside(byte))?;
    let end = data.iter().rposition(|byte| !outside(byte))? + 1;
    let digits = &data[start..end];
    if digits.len() > 3 || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(
        digits
            .iter()
            .fold(0, |code, digit| code * 10 + u64::from(digit - b'0')),
    )
}

/// `judge_batch` returns each harness result under its harness name, from the batch's exit `code`
/// and output `text`.
///
/// # Errors
///
/// `judge_batch` returns the first error it encounters. It requires exactly one Kani header line
/// matching the first line of `version`. The header must report exactly one CBMC version: the
/// version [`compared`] records for the declared release. The started and reported harness names
/// must match `names`. `judge_batch` propagates the first [`judge_harness`] refusal in `names`
/// order, preserving its code. It then requires exactly one `Complete` line reporting the batch's
/// harness count, and requires `code` to equal 0. `judge_batch` returns [`Error::Index`] when
/// `version` has zero lines, and [`Error::Key`] when the release lookup in [`compared`] or a
/// harness name lookup in `expected` fails.
pub fn judge_batch(
    expected: &Declaration,
    version: &Text,
    names: &[String],
    code: u64,
    text: &str,
) -> Result<BTreeMap<String, HarnessResult>, Error> {
    let lines = split_lines(text);
    let Blocks {
        found, unclaimed, ..
    } = reported(expected, version, names, &lines, text)?;
    let mut results = BTreeMap::new();
    for name in names {
        let Some(declared) = expected.harnesses.get(name) else {
            return Err(Error::Key(Text::from(name.as_str()).repr()));
        };
        // `found` holds exactly the names of `batch`, so every name has its result lines.
        let result = judge_harness(name, declared, &found[name])?;
        results.insert(name.clone(), result);
    }
    let count = names.len();
    let stripped: Vec<&str> = lines.iter().map(|line| strip_str(line)).collect();
    let complete: Vec<&str> = stripped
        .iter()
        .copied()
        .filter(|line| COMPLETE.is_match(line))
        .collect();
    let credited =
        format!("Complete - {count} successfully verified harnesses, 0 failures, {count} total.");
    if complete != [credited.as_str()] {
        return Err(tool_failure(format!(
            "the run prints {} Complete lines, {}; one for the batch's {count} harnesses credits",
            complete.len(),
            listed(complete.iter().copied().take(2))
        ))
        .into());
    }
    if code != 0 {
        return Err(tool_failure(format!("the run exited {code}")).into());
    }
    let present: Vec<&str> = stripped
        .iter()
        .copied()
        .filter(|line| !line.is_empty())
        .collect();
    let trailer = &present[present.len().saturating_sub(2)..];
    let unclaimed: Vec<&str> = unclaimed.iter().map(String::as_str).collect();
    if unclaimed != [SUMMARY, credited.as_str()] || trailer != unclaimed.as_slice() {
        return Err(tool_failure(format!(
            "the run prints {} lines outside its harness results, {}; a credited run prints its \
             harness starts and results, then ends with Manual Harness Summary: and its Complete line",
            unclaimed.len(),
            listed(unclaimed.iter().take(3).map(|line| head(line)))
        ))
        .into());
    }
    Ok(results)
}

/// `reported` returns the results that the output `text` holds of the batch `names`. Its lines are
/// `lines`, its header names the Kani of `version` and the CBMC of the declared release, and the
/// names that it starts and reports are those of the batch.
///
/// # Errors
///
/// A header, a start or a result other than those, in the order and the words of [`judge_batch`].
fn reported(
    expected: &Declaration,
    version: &Text,
    names: &[String],
    lines: &[&str],
    text: &str,
) -> Result<Blocks, Error> {
    let header: Vec<&str> = lines
        .iter()
        .copied()
        .take_while(|line| !START.is_match(strip_str(line)))
        .collect();
    let Some(identified) = version.splitlines().into_iter().next() else {
        return Err(Error::Index("list index out of range".to_owned()));
    };
    let kani: Vec<&str> = header
        .iter()
        .map(|line| strip_str(line))
        .filter(|line| line.starts_with("Kani Rust Verifier"))
        .collect();
    if !matches!(kani.as_slice(), [line] if identified == *line) {
        return Err(tool_failure(format!(
            "the run reports Kani {}; the identified Kani is {}",
            listed(kani),
            identified.repr()
        ))
        .into());
    }
    let cbmc = cbmc_versions(header.iter().copied());
    let Some((bundled, _)) = compared(&expected.kani) else {
        return Err(Error::Key(Text::from(expected.kani.as_str()).repr()));
    };
    if cbmc != [bundled] {
        return Err(tool_failure(format!(
            "the run reports CBMC {}; the cbmc arguments were compared under Kani {} with CBMC {bundled}",
            listed(cbmc.iter().map(String::as_str)),
            expected.kani
        ))
        .into());
    }
    let reported = blocks(text)?;
    let Blocks { found, started, .. } = &reported;
    let batch: BTreeSet<&str> = names.iter().map(String::as_str).collect();
    if !started.iter().map(String::as_str).eq(batch.iter().copied())
        || !found.keys().map(String::as_str).eq(batch.iter().copied())
    {
        let missing = batch
            .iter()
            .copied()
            .filter(|name| !found.contains_key(*name))
            .take(3);
        return Err(tool_failure(format!(
            "the run checked {} and reported {} of the batch's {} harnesses; no result for {}",
            started.len(),
            found.len(),
            names.len(),
            listed(missing)
        ))
        .into());
    }
    Ok(reported)
}

/// `failed_checks` returns the description of each failed check of the harness `name`, in the order of
/// the output `text`: that of a batch of this one harness which ran to its end, failed and exited
/// with `code`. A description is what stands behind `Failed Checks: ` up to the end of its line, with
/// no white space taken off.
///
/// # Errors
///
/// The refusals of [`reported`] and of [`summaries`]. A tool failure where `code` is not 1; where the
/// result has no one check summary with a failed check; where it holds a line that no failed result
/// has, as where a description goes on behind its first line or the result ends ahead of its verdict;
/// where it describes another count of checks than its summary; and where the batch does not end with
/// the lines of one failed harness.
pub fn failed_checks(
    expected: &Declaration,
    version: &Text,
    name: &str,
    code: u64,
    text: &str,
) -> Result<Vec<String>, Error> {
    let lines = split_lines(text);
    let Blocks {
        found, unclaimed, ..
    } = reported(expected, version, &[name.to_owned()], &lines, text)?;
    let result = &found[name];
    let broken = |why: String| Err(Error::from(tool_failure(format!("{name} {why}"))));
    let checks = summaries(result, "failed", name, "check summary")?;
    let &[[failed @ 1..=u64::MAX, ..]] = checks.as_slice() else {
        return broken("prints no one check summary with a failed check".to_owned());
    };
    let covers = summaries(result, "cover properties satisfied", name, "cover summary")?;
    let mut rest = lines
        .iter()
        .copied()
        .skip_while(|line| !RESULT.is_match(strip_str(line)))
        .skip(1)
        .peekable();
    let (mut descriptions, mut others) = (Vec::new(), Vec::new());
    while let Some(line) = rest.next() {
        let stripped = strip_str(line);
        let description = line.strip_prefix(FAILED_CHECK);
        match description.filter(|_| rest.next_if(|line| PLACE.is_match(line)).is_some()) {
            Some(description) => descriptions.push(description.to_owned()),
            None if stripped.is_empty() => {}
            None => others.push(stripped),
        }
        if TIME.is_match(stripped) {
            break;
        }
    }
    let whole = match others.as_slice() {
        [first, summary, middle @ .., verdict, time] => {
            *first == "VERIFICATION RESULT:"
                && CHECK_SUMMARY.1.is_match(summary)
                && middle.len() == covers.len()
                && covers.len() <= 1
                && middle.iter().all(|line| COVER_SUMMARY.1.is_match(line))
                && *verdict == "VERIFICATION:- FAILED"
                && TIME.is_match(time)
        }
        _ => false,
    };
    if !whole {
        return broken(format!(
            "prints {}; beside its failed checks, each of one line with its place behind it, a \
             failed result is VERIFICATION RESULT:, its summaries, VERIFICATION:- FAILED and \
             Verification Time",
            listed(others.iter().map(|line| head(line)))
        ));
    }
    if descriptions.len() as u64 != failed {
        return broken(format!(
            "describes {} of its {failed} failed checks",
            descriptions.len()
        ));
    }
    let ending = [
        SUMMARY.to_owned(),
        format!("Verification failed for - {name}"),
        "Complete - 0 successfully verified harnesses, 1 failures, 1 total.".to_owned(),
    ];
    if unclaimed != ending || code != 1 {
        return broken(format!(
            "fails in a run that exited {code} and ends with {}",
            listed(unclaimed.iter().take(3).map(|line| head(line)))
        ));
    }
    Ok(descriptions)
}

/// `split_lines` follows Python's `str.splitlines` semantics.
fn split_lines(text: &str) -> Vec<&str> {
    let ranges: Vec<_> = Text::from(text).line_ranges().collect();
    ranges.into_iter().map(|range| &text[range]).collect()
}

fn head(line: &str) -> &str {
    line.char_indices()
        .nth(80)
        .map_or(line, |(at, _)| &line[..at])
}

/// `listed` writes `items` as Python writes a list of strings.
pub(crate) fn listed<'a>(items: impl IntoIterator<Item = &'a str>) -> String {
    repr(&Value::Array(
        items
            .into_iter()
            .map(|item| Value::String(Text::from(item)))
            .collect(),
    ))
}

fn tool_failure(reason: String) -> Refusal {
    Refusal::new(Code::ToolFailure, reason)
}

fn mismatch(reason: String) -> Refusal {
    Refusal::new(Code::Mismatch, reason)
}

#[cfg(test)]
#[path = "output_tests.rs"]
mod tests;
