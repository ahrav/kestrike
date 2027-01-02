//! `judge_fleet_scenarios` returns the reasons the fleet catalog's run lines disagree with the
//! `fleet-scenarios` row's `judged` and `hostile` tables or with the count line and the situations line
//! that close the run lines.
//!
//! A legal run names its group's verdicts in order, each with ` pass`, and requires as many situations
//! as its group names. A hostile run ends under its entry's profile in its entry's credit, requires as
//! many situations as its entry names and names its entry's verdicts; under a credit that starts with
//! `FAIL `, the first `FAIL ` word of its verdicts equals the credit, and under any other credit no
//! verdict's word starts with `FAIL `. Each run reaches what it requires and names what it reached in
//! a bracketed field behind its two counts: as many names as it counts reached, and, where the judge
//! read the names its scenario requires, each of them one of those and none more often than the
//! scenario's list holds it. A run line without the bracketed field stands outside the run line's
//! form; a line otherwise in the form whose field holds other than as many names as the line counts
//! reached is in the form and fails on that count. Where one count line stands and its totals prefix
//! reads, it counts the legal and the hostile run lines, and each hostile scenario of the table runs once
//! on each root number of its range. Where one situations line stands, it names each situation once with
//! the count of the places in which the run lines name it, and no other: a situation that a run line
//! names twice counts twice, and an item the judge cannot read gives one reason for
//! the line. Where one digests line stands, the lane's own process and each of the two fresh processes
//! report one digest row for each scenario the row's members name and one for the drawn cycles, on the
//! root the line names, and each fresh process's row holds the value of the lane's own, whose credit is
//! the one its scenario requires: the `credit` of the scenario's entry in the `hostile` table, and
//! `pass` for a scenario without an entry and for the drawn cycles. A digest row counts in the form the
//! worker writes it in: from its first code point to its last in the text the judge is given, with no
//! blank at either end, its label and its root in decimal digits with no leading zero, and each
//! process's rows in the order of the row's members, the drawn cycles last. The judge is given a run
//! as the selector's reader gives it, with a terminal's colour sequences taken out and split at each
//! line break the reader knows, and not as the worker's comparison reads its own lines. The judge
//! decides what a line is by
//! the line it is given, but for a digest row that comes with the untrimmed text of it beside its
//! line ([`judge_run`]): the digest rule and the rule on a line in another test's place both tell
//! such a row by that text once it is stripped, and [`digest_reasons`] states when it holds the row
//! to its form on that text as it stands. The digests line credits nothing without those rows.
//!
//! The row names two tests, and the judge reads each line from the one that prints it: the digest rows
//! with no label from the case that reports the digests of the lane's own process ([`DIGEST_CASE`]),
//! and every other line from the sweep ([`SWEEP`]). A line the judge reads that stands in the output
//! of another test the row lists counts for no other rule of this judge, and the judge gives one
//! reason for each pair of such a test and the test whose lines it printed, with their count. The
//! rules every row holds, its witnesses and its member expression, search that line as any other.
//!
//! The judge returns [`Error::Fault`] for a line that holds a lone surrogate before it reads the row. It
//! reads the row's `judged` table before it matches any run line, reads each other member where a line
//! needs it, and returns [`Error::Fault`] for a member it cannot read.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::LazyLock;

use regex::Regex;

use super::Error;
use super::inventory::scenario_of;
use crate::classes::{NONSPACE, compiled};
use crate::json::{Object, Value};
use crate::python::{self, equal, repr};
use crate::text::{Text, strip_str, text};

const FLEET_SCENARIO_LINE: &str = "fleet: scenario ";
const FLEET_SCENARIO_COUNT: &str = "fleet: scenarios: ";
const FLEET_SITUATIONS: &str = "fleet: situations reached: ";

/// A run line: group 1 holds the scenario, group 2 the root, group 3 the profile, group 4 the verdicts,
/// group 5 the credit, group 6 the count of the situations the run reached, group 7 the count its
/// scenario requires, and group 8 the names of the situations it reached, joined by `, `, each as the
/// situations line writes a name, and empty for a run that reached none.
static FLEET_SCENARIO: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        concat!(
            r"\Afleet: scenario ([a-z0-9-]+) root ([0-9]{{1,9}}) profile ({nonspace}+): (.*); ",
            r"credit ([^;]*); situations ([0-9]{{1,9}}) of ([0-9]{{1,9}}) ",
            r"\[((?:[a-z0-9-]+(?:, [a-z0-9-]+)*)?)\]; identity [0-9a-f]{{16}}\z",
        ),
        nonspace = NONSPACE
    ))
});

static FLEET_VERDICT: LazyLock<Regex> =
    LazyLock::new(|| compiled(r"\A([a-z ]+) (pass|unrun \[.*|FAIL \[.*)\z"));

static FLEET_SCENARIO_TOTALS: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Afleet: scenarios: ([0-9]{1,9}) legal runs passed and ([0-9]{1,9}) hostile runs ended in their required outcome on roots ([0-9]{1,9}) to ([0-9]{1,9}), ",
    )
});

static COUNT_ITEM: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A([a-z0-9-]+) ([0-9]{1,9})\z"));

/// The digests line: group 1 holds the count of digest rows it closes and group 2 their root.
static FLEET_DIGESTS: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Afleet: ([0-9]{1,9}) scenario digests of root ([0-9]{1,9}) reported alike by two fresh processes\z",
    )
});

/// A digest row: group 1 holds the label of the fresh process that reported it and is unset on the
/// row the lane's own process prints, group 2 the scenario, group 3 the root and group 4 the value.
/// The label and the root stand as the worker prints a number: in decimal digits with no leading
/// zero, so `process 02` and `root 01` are outside the form.
/// The value holds the form the worker writes it in to its last code point: the run's credit word,
/// which is `pass`, `FAIL [rule] at place`, `inconclusive [why]` or `unrun [why]` and holds no
/// semicolon, as on a run line, then `; digest ` and the 64 lower-case hexadecimal digits of the
/// report's hash. The form admits each credit word the worker writes; [`digest_reasons`] holds a
/// row's credit to the one its scenario requires.
static FLEET_DIGEST: LazyLock<Regex> = LazyLock::new(|| {
    compiled(concat!(
        r"\Afleet: (?:process (0|[1-9][0-9]{0,8}) )?scenario-digest ([a-z0-9-]+) ",
        r"root (0|[1-9][0-9]{0,8}): ",
        r"((?:pass|FAIL \[[^;]*\] at [^;]*|inconclusive \[[^;]*\]|unrun \[[^;]*\])",
        r"; digest [0-9a-f]{64})\z",
    ))
});

const FLEET_DIGEST_ROW: &str = "fleet: scenario-digest ";
const FLEET_PROCESS_ROW: &str = "fleet: process ";

/// `digest_row` holds for a stripped line that starts as a digest row, with a process's label or
/// without one. [`digest_reasons`] states when the judge compares such a line and how it reads the
/// untrimmed text of it.
pub(super) fn digest_row(stripped: &str) -> bool {
    stripped.starts_with(FLEET_DIGEST_ROW) || stripped.starts_with(FLEET_PROCESS_ROW)
}

/// A digest row untrimmed: the place of its line among the lines of the test that printed it, and
/// the text of the row from its first byte to its line's end in the run as the judge's caller read
/// it, with the blanks the stripped line lost.
pub(super) type Untrimmed = (usize, Text);

/// The test of the row that sweeps the catalog. It prints the run lines, the count line, the situations
/// line, each fresh process's digest rows under the process's label and the digests line.
pub(super) const SWEEP: &str = "fleet::every_scenario_passes_on_roots_1_to_16";

/// The test of the row that prints the digest rows of the lane's own process, which hold no label. The
/// sweep runs it alone in each of its two fresh processes.
pub(super) const DIGEST_CASE: &str = "fleet::every_scenario_reports_its_root_1_digest";

/// The name of the digest row of the drawn cycles, which closes each process's rows.
const FLEET_CYCLES: &str = "cycles";

/// The labels of the two fresh processes whose digest rows the lane prints.
const FLEET_PROCESSES: [u32; 2] = [1, 2];

/// `closing_line` returns the one line of `lines` that starts with `start`, or `None` where no line or
/// several do; for several it adds the reason `<count> lines start with <start as Text::repr writes it>`
/// to `reasons`.
pub(super) fn closing_line<'a>(
    lines: impl IntoIterator<Item = &'a Text>,
    start: &str,
    reasons: &mut Vec<Text>,
) -> Option<&'a Text> {
    let start = Text::from(start);
    let mut found = lines.into_iter().filter(|line| line.starts_with(&start));
    let first = found.next()?;
    match found.count() {
        0 => Some(first),
        more => {
            reasons.push(text!(more + 1, " lines start with ", start.repr()));
            None
        }
    }
}

/// `items_of` drops as many code points from the front of `line` as `prefix` holds, splits the rest at
/// each `, ` and returns each item's name and count. It returns `None` where an item is other than a
/// name of `[a-z0-9-]` characters, a blank and one to nine ASCII digits.
fn items_of<'a>(line: &'a Text, prefix: &str) -> Option<Vec<(&'a str, u32)>> {
    let bytes = line.as_bytes();
    let at = (0..bytes.len())
        .filter(|&at| bytes[at] & 0xc0 != 0x80)
        .nth(prefix.chars().count())
        .unwrap_or(bytes.len());
    std::str::from_utf8(&bytes[at..])
        .ok()?
        .split(", ")
        .map(|item| {
            let found = COUNT_ITEM.captures(item)?;
            let (_, [name, count]) = found.extract();
            Some((name, digits(count)))
        })
        .collect()
}

/// `counts_of` returns the count of each item [`items_of`] reads, and `None` where [`items_of`] returns
/// `None`.
pub(super) fn counts_of(line: &Text, prefix: &str) -> Option<Vec<u32>> {
    let items = items_of(line, prefix)?;
    Some(items.into_iter().map(|(_, count)| count).collect())
}

/// `digits` reads a group of one to nine ASCII digits.
///
/// # Panics
///
/// `digits` panics where `group` is no decimal number that fits in a `u32`.
pub(super) fn digits(group: &str) -> u32 {
    group
        .parse()
        .expect("nine ASCII digits or fewer fit in a u32")
}

/// A test of the row with the lines it printed, each without its line break.
pub type Printed<'a> = (&'a Text, &'a [Text]);

/// `judge_fleet_scenarios` returns the reasons that `printed`, each test of the row in the row's order
/// with its output lines, disagrees with `row`: those of each run line in order, then the count of
/// scenario lines outside the run line's form, then those of the count line, of the situations line and
/// of the digest rows ([`digest_reasons`]), then those of the lines a test prints in another's place
/// ([`misplaced_reasons`]). A run line holds its form to its last code point, so one
/// that ends in a line feed stands outside the form, and so does one without the bracketed field of
/// the situations it reached. A count line, a situations line or a digests line
/// that is absent, and a count line outside its totals form, give no reason, so for a `row` whose
/// `judged` table the judge reads, tests without a line give an empty list.
///
/// The judge reads each line from the test that prints it. The run lines, the count line, the
/// situations line, the digest rows under a label and the digests line count from [`SWEEP`] alone, and
/// the digest rows with no label from [`DIGEST_CASE`] alone. A line of one of those kinds in the output
/// of another test of `printed` counts for no other rule of this judge, and the judge gives one reason
/// for each pair of such a test and the test whose lines it printed: the row's witnesses and its member
/// expression search the joined lines of the row's tests, so without that reason a digests line in the
/// digest case's output would meet its witness while the judge read none and held no digest row.
///
/// A run line names as many situations as it counts reached. Where the judge read the names the run's
/// scenario requires, each name of the line is one of them, and the line holds none more often than
/// the scenario's list: for a legal run of a scenario of the `judged` table, and for a hostile run that
/// ends under its entry's profile in its entry's credit. The situations line counts, for each name, the
/// run lines in the form that name it, each once for each place the line holds the name. Its reasons
/// stand in the order of the situations' names.
///
/// The judge reads each line as it is given, with no blank taken from either end: a line counts as a
/// run line, a count line, a situations line or a digest row by its first code
/// points, and a digest row holds its form from its first code point to its last.
///
/// # Errors
///
/// [`Error::Fault`] names the line that holds a lone surrogate, by its number from 1 over the tests'
/// lines in order, or the row or the
/// member of `row` the judge cannot read, and either that value's type or that it is absent: a row other
/// than an object or without a member the judge reads; a `judged` table other than a list or an empty
/// string or object; a group other than an object or without `scenarios`; `scenarios` that do not
/// iterate or that name a list or an object; a group without `verdicts` or `situations`, or with
/// `situations` other than a list of strings, where its `scenarios` hold an item; a `hostile` table
/// other than an object where a hostile line or a digest row of the lane's process reads it, or
/// without a length where the count line reads it; and a hostile entry other than an object or null,
/// without a member its line or its digest row reads, or with `situations` other than a list of
/// strings where its line reads them; and `members` that are absent or no list of strings where one
/// digests line stands.
pub fn judge_fleet_scenarios(row: &Value, printed: &[Printed<'_>]) -> Result<Vec<Text>, Error> {
    judge_run(row, printed, &[])
}

/// `judge_run` judges as [`judge_fleet_scenarios`] does, with the digest rows untrimmed
/// beside the lines. `rows` gives, for each test of `printed` in order, the
/// digest rows among its lines untrimmed, in the order of their places; a test without an entry has
/// none. The digest rule and the rule on a line in another test's place tell a digest row by
/// `rows`, and [`digest_reasons`] states when and how it compares that text.
///
/// # Panics
///
/// `judge_run` panics where it reads an untrimmed row that holds a lone surrogate. Its caller passes
/// the rows of a run whose every line holds scalar values.
pub(super) fn judge_run(
    row: &Value,
    printed: &[Printed<'_>],
    rows: &[&[Untrimmed]],
) -> Result<Vec<Text>, Error> {
    let mut every = printed.iter().flat_map(|(_, lines)| lines.iter());
    if let Some(at) = every.position(|line| line.to_str().is_none()) {
        return Err(Error::Fault(Text::from(format!(
            "the judge cannot read line {}: it holds a lone surrogate",
            at + 1
        ))));
    }
    let judged = judged_table(row)?;
    let swept = lines_of(printed, SWEEP);
    let mut reasons = Vec::new();
    let (mut legal, mut unread) = (0usize, 0usize);
    let mut hostile: BTreeMap<(String, u32), usize> = BTreeMap::new();
    let mut reaching: BTreeMap<&str, u64> = BTreeMap::new();
    let start = Text::from(FLEET_SCENARIO_LINE);
    for line in swept.clone().filter(|line| line.starts_with(&start)) {
        let line = line.to_str().expect("each line passed the surrogate check");
        let Some(found) = FLEET_SCENARIO.captures(line) else {
            unread += 1;
            continue;
        };
        let (name, root, profile) = (&found[1], &found[2], &found[3]);
        let run = format!("{name} root {root}");
        let (hit, required) = (digits(&found[6]), digits(&found[7]));
        let reached: Vec<&str> = found
            .get(8)
            .expect("the run line's form holds its names")
            .as_str()
            .split(", ")
            .filter(|name| !name.is_empty())
            .collect();
        let situations = if profile == "legal" {
            legal += 1;
            let group = judged.get(&Text::from(name));
            match group {
                None => reasons.push(text!(run, " is no legal scenario of the row")),
                Some((verdicts, situations)) => {
                    let names =
                        found[4]
                            .split("; ")
                            .map(|verdict| match verdict.strip_suffix(" pass") {
                                Some(kept) => Value::String(Text::from(kept)),
                                None => Value::Null,
                            });
                    let names = Value::Array(names.collect());
                    if !equal(&names, verdicts) || required as usize != situations.len() {
                        reasons.push(text!(
                            run,
                            " judges ",
                            repr(&names),
                            " of ",
                            required.to_string(),
                            " situations, the row ",
                            python::str_of(verdicts),
                            " of ",
                            situations.len().to_string()
                        ));
                    }
                }
            }
            group.map(|(_, situations)| *situations)
        } else {
            *hostile.entry((name.to_owned(), digits(root))).or_default() += 1;
            let want = hostile_entry(row, name)?;
            let (reason, situations) =
                hostile_reason(want, name, &run, profile, &found[5], required, &found[4])?;
            reasons.extend(reason);
            situations
        };
        if reached.len() != hit as usize {
            reasons.push(Text::from(format!(
                "{run} counts {hit} situations reached and names {}",
                reached.len()
            )));
        }
        if let Some(declared) = situations.filter(|declared| !within(&reached, declared)) {
            let names = reached.iter().map(|name| Value::String(Text::from(*name)));
            reasons.push(text!(
                run,
                " reaches ",
                repr(&Value::Array(names.collect())),
                ", the row names ",
                repr(&Value::Array(declared.to_vec())),
                " for its scenario"
            ));
        }
        for name in reached {
            *reaching.entry(name).or_default() += 1;
        }
        if hit != required {
            reasons.push(Text::from(format!(
                "{run} reached {hit} of {required} situations"
            )));
        }
    }
    if unread > 0 {
        reasons.push(Text::from(format!(
            "{unread} scenario lines are outside the run line's form"
        )));
    }
    let count = closing_line(swept.clone(), FLEET_SCENARIO_COUNT, &mut reasons);
    if let Some(totals) = count.and_then(|line| {
        FLEET_SCENARIO_TOTALS
            .captures(scalar(line))
            .map(|found| [1, 2, 3, 4].map(|at| digits(&found[at])))
    }) {
        count_reasons(row, totals, legal, &hostile, &mut reasons)?;
    }
    if let Some(line) = closing_line(swept.clone(), FLEET_SITUATIONS, &mut reasons) {
        situation_reasons(line, &reaching, &mut reasons);
    }
    let own = rows_of(printed, rows, DIGEST_CASE);
    digest_reasons(row, rows_of(printed, rows, SWEEP), own, &mut reasons)?;
    misplaced_reasons(printed, rows, &mut reasons);
    Ok(reasons)
}

/// A line of a test with the reader's untrimmed text of it, where the line is a digest row of a lane's
/// run.
type Read<'a> = (&'a Text, Option<&'a Text>);

/// `opens` gives the text whose first code points say what a line is: the line, or for a digest row
/// that comes with its untrimmed text that text once it is stripped. The rule on a row's form and
/// the rule on a line in another test's place both decide by it.
///
/// # Panics
///
/// `opens` panics for an untrimmed row that holds a lone surrogate. Its callers pass the rows of a
/// run whose every line holds scalar values.
fn opens<'a>((line, untrimmed): Read<'a>) -> &'a str {
    match untrimmed {
        None => scalar(line),
        Some(row) => strip_str(row.to_str().expect("a row of a run holds scalar values")),
    }
}

/// `rows_where` gives each line of the tests of `printed` that `of` holds for, in the order of
/// `printed`, with its untrimmed text where `rows` holds one at the line's place.
fn rows_where<'a>(
    printed: &'a [Printed<'a>],
    rows: &'a [&'a [Untrimmed]],
    of: impl Fn(&Text) -> bool + Clone + 'a,
) -> impl Iterator<Item = Read<'a>> + Clone {
    let tests = printed.iter().enumerate();
    tests
        .filter(move |(_, (test, _))| of(test))
        .flat_map(move |(entry, (_, lines))| {
            let rows = rows.get(entry).copied().unwrap_or_default();
            lines.iter().enumerate().map(move |(place, line)| {
                let found = rows.binary_search_by_key(&place, |(at, _)| *at).ok();
                (line, found.map(|at| &rows[at].1))
            })
        })
}

/// `rows_of` gives each line that the test `case` printed, in the order of `printed`, with its
/// untrimmed text where `rows` holds one at the line's place.
fn rows_of<'a>(
    printed: &'a [Printed<'a>],
    rows: &'a [&'a [Untrimmed]],
    case: &'static str,
) -> impl Iterator<Item = Read<'a>> + Clone {
    rows_where(printed, rows, move |test| *test == case)
}

/// `lines_of` gives the lines that the test `case` printed, in the order of `printed`.
fn lines_of<'a>(
    printed: &'a [Printed<'a>],
    case: &'static str,
) -> impl Iterator<Item = &'a Text> + Clone {
    printed
        .iter()
        .filter(move |(test, _)| **test == case)
        .flat_map(|(_, lines)| lines.iter())
}

/// `scalar` reads a line that passed the judge's surrogate check.
fn scalar(line: &Text) -> &str {
    line.to_str().expect("each line passed the surrogate check")
}

/// `printer` names the test of the row that prints a line the judge reads, by `opens`, the bytes
/// of the text that says what the line is: [`DIGEST_CASE`] for a digest row with no label, and
/// [`SWEEP`] for every other line.
pub(super) fn printer(opens: &[u8]) -> &'static str {
    if opens.starts_with(FLEET_DIGEST_ROW.as_bytes()) {
        DIGEST_CASE
    } else {
        SWEEP
    }
}

/// `read_by_the_judge` holds for a line of a kind the judge reads: a scenario line, a count line, a
/// situations line, a digest row with or without a label, and a digests line.
fn read_by_the_judge(line: &str) -> bool {
    const STARTS: [&str; 5] = [
        FLEET_SCENARIO_LINE,
        FLEET_SCENARIO_COUNT,
        FLEET_SITUATIONS,
        FLEET_DIGEST_ROW,
        FLEET_PROCESS_ROW,
    ];
    STARTS.iter().any(|start| line.starts_with(start)) || FLEET_DIGESTS.is_match(line)
}

/// `misplaced_reasons` adds, for each test of `printed` in its order and for each of [`SWEEP`] and
/// [`DIGEST_CASE`] other than that test, the reason that the test prints lines the other prints: the
/// count of the test's lines that the judge reads and that [`printer`] gives to the other. Such a line
/// counts in no other rule of the judge. The rule tells what a line is by [`opens`], the text by
/// which [`digest_reasons`] tells a digest row, so a digest row that the run holds with a blank ahead
/// of it, on a line of its own or behind the `... ` of a start line, is a row of the test that
/// prints rows of its start for both rules.
fn misplaced_reasons(printed: &[Printed<'_>], rows: &[&[Untrimmed]], reasons: &mut Vec<Text>) {
    let mut tests: Vec<&Text> = Vec::new();
    for (test, _) in printed {
        if !tests.contains(test) {
            tests.push(test);
        }
    }
    for test in tests {
        for owner in [SWEEP, DIGEST_CASE] {
            if *test == owner {
                continue;
            }
            let lines = rows_where(printed, rows, |name| name == test)
                .map(opens)
                .filter(|opens| read_by_the_judge(opens) && printer(opens.as_bytes()) == owner)
                .count();
            if lines > 0 {
                reasons.push(text!(
                    test,
                    " prints ",
                    lines.to_string(),
                    " lines that ",
                    owner,
                    " prints"
                ));
            }
        }
    }
}

/// `digest_reasons` adds the reasons the digest rows disagree with the row where exactly one digests
/// line stands among `swept`, the sweep's lines; several digests lines give one reason and none gives
/// none, and in both the function returns before it parses or compares a digest row.
/// The rows are the lines that start as a digest row in the output of the test that prints them: the
/// lane's own process prints a row with no label, which counts among `own`, the digest case's lines,
/// and each of the two fresh processes prints its rows under its label, which count among `swept`. A
/// line that starts as such a digest row and does not hold the row's form from its first code point
/// to its last, its value among it, is a row outside the form: it is counted, and it is neither held
/// as a process's row nor compared. A line that comes with the untrimmed text of it is a digest
/// row of the start that text holds once it is stripped, and where that start is the one of a row
/// of the test that printed the line, it holds the form on that text as it stands, so a row that
/// stands in that text with a blank ahead of it or behind it is outside the form; a text of the other
/// test's start is not held to the form there.
/// The worker compares a fresh process's rows
/// with its own untrimmed and in order, so a row with a blank at either end, a label or a root with a
/// leading zero and a process's rows in another order are no rows the worker's comparison passed.
/// For the root the digests line names, the lane's process
/// and each of the two fresh processes report one row for each scenario the row's `members` name and
/// one for the drawn cycles, and no other; each fresh process's row holds the value of the lane's own;
/// the lane's own row carries the credit its scenario requires, which is the `credit` of the
/// scenario's entry in the row's `hostile` table, and `pass` for a scenario without an entry and for
/// the drawn cycles; and the digests line counts those rows of one process. Each process's rows stand
/// in the order of the row's members, the drawn cycles last, which is the order of the fleet's
/// catalog that the worker prints and compares them in; where a process repeats a scenario's row, its
/// first row of the scenario holds the place. The reasons stand in this
/// order: the rows outside the form, the rows under another label, the digests line's count, then for
/// the lane's process and each fresh process its missing and repeated rows, in the members' order,
/// its rows outside the membership and its rows out of the members' order, then the lane's rows of
/// another credit than the required one, in the members' order, then each fresh process's values
/// that differ.
///
/// # Errors
///
/// [`Error::Fault`] for `members` that are absent or no list of strings, where one digests line stands,
/// and, as for a hostile run line, where the lane's process holds one digest row of a scenario the
/// members name: for a `hostile` table that is absent or no object, and for the scenario's entry where
/// it is neither an object nor null or lacks `credit`.
fn digest_reasons<'a>(
    row: &Value,
    swept: impl Iterator<Item = Read<'a>> + Clone,
    own: impl Iterator<Item = Read<'a>>,
    reasons: &mut Vec<Text>,
) -> Result<(), Error> {
    let mut closing = swept
        .clone()
        .filter_map(|(line, _)| FLEET_DIGESTS.captures(scalar(line)));
    let Some(found) = closing.next() else {
        return Ok(());
    };
    let more = closing.count();
    if more > 0 {
        reasons.push(Text::from(format!(
            "{} lines close the scenario digests",
            more + 1
        )));
        return Ok(());
    }
    let (count, root) = (digits(&found[1]), digits(&found[2]));
    let members = member_of(row, "members")?;
    let Value::Array(members) = members else {
        return Err(unreadable("the row's `members`", Some(members)));
    };
    let mut wanted: Vec<&[u8]> = Vec::new();
    let mut seen: BTreeSet<&[u8]> = BTreeSet::new();
    for member in members {
        let Value::String(member) = member else {
            return Err(unreadable("a member of the row", Some(member)));
        };
        let scenario = scenario_of(member);
        if seen.insert(scenario) {
            wanted.push(scenario);
        }
    }
    if seen.insert(FLEET_CYCLES.as_bytes()) {
        wanted.push(FLEET_CYCLES.as_bytes());
    }
    let mut held: BTreeMap<(Option<u32>, &[u8]), Vec<&str>> = BTreeMap::new();
    // The place in `wanted` of each scenario a process holds a row of, in the order of the process's
    // first row of each.
    let mut printed: BTreeMap<Option<u32>, Vec<usize>> = BTreeMap::new();
    let mut strays: BTreeMap<Option<u32>, usize> = BTreeMap::new();
    let mut others: BTreeMap<u32, usize> = BTreeMap::new();
    let mut outside = 0usize;
    let rows = swept
        .map(|read| (read, FLEET_PROCESS_ROW))
        .chain(own.map(|read| (read, FLEET_DIGEST_ROW)));
    for (read, start) in rows {
        // The row as its form reads it, and the text whose first code points say what the line is.
        let opens = opens(read);
        let line = match read.1 {
            None => opens,
            Some(row) => row.to_str().expect("a row of a run holds scalar values"),
        };
        if !opens.starts_with(start) {
            continue;
        }
        let Some(found) = FLEET_DIGEST.captures(line) else {
            outside += 1;
            continue;
        };
        let label = found.get(1).map(|label| digits(label.as_str()));
        let (name, value) = (
            found.get(2).expect("group 2"),
            found.get(4).expect("group 4"),
        );
        let name = name.as_str().as_bytes();
        match label {
            Some(label) if !FLEET_PROCESSES.contains(&label) => {
                *others.entry(label).or_default() += 1;
            }
            _ if digits(&found[3]) == root && seen.contains(name) => {
                let rows = held.entry((label, name)).or_default();
                if rows.is_empty() {
                    let place = wanted.iter().position(|wanted| *wanted == name);
                    printed.entry(label).or_default().extend(place);
                }
                rows.push(value.as_str());
            }
            _ => *strays.entry(label).or_default() += 1,
        }
    }
    if outside > 0 {
        reasons.push(Text::from(format!(
            "{outside} digest rows are outside the row's form"
        )));
    }
    let holder = |label: Option<u32>| match label {
        None => "the lane's process".to_owned(),
        Some(label) => format!("process {label}"),
    };
    for (label, rows) in &others {
        reasons.push(Text::from(format!(
            "process {label} reports {rows} digest rows, where the lane starts processes 1 and 2"
        )));
    }
    if count as usize != wanted.len() {
        reasons.push(Text::from(format!(
            "the digests line counts {count} scenario digests, the row's members name {} with the drawn cycles",
            wanted.len()
        )));
    }
    let holders = [None].into_iter().chain(FLEET_PROCESSES.map(Some));
    for label in holders {
        for name in &wanted {
            let rows = held.get(&(label, *name)).map_or(0, Vec::len);
            let shown = String::from_utf8_lossy(name);
            match rows {
                1 => {}
                0 => reasons.push(Text::from(format!(
                    "{} reports no digest row of {shown} root {root}",
                    holder(label)
                ))),
                rows => reasons.push(Text::from(format!(
                    "{} reports {rows} digest rows of {shown} root {root}",
                    holder(label)
                ))),
            }
        }
        if let Some(rows) = strays.get(&label) {
            reasons.push(Text::from(format!(
                "{} reports {rows} digest rows outside the row's scenarios on root {root}",
                holder(label)
            )));
        }
        let places = printed.get(&label).map_or(&[][..], Vec::as_slice);
        if places.windows(2).any(|pair| pair[0] > pair[1]) {
            reasons.push(Text::from(format!(
                "{} reports its digest rows out of the order of the row's members",
                holder(label)
            )));
        }
    }
    // A fresh process's row is held to the value of the lane's own below, so the credit of the lane's
    // row is the credit of each row that passes that comparison.
    let pass = Value::String(Text::from("pass"));
    for name in &wanted {
        let Some([own]) = held.get(&(None, *name)).map(Vec::as_slice) else {
            continue;
        };
        let shown = String::from_utf8_lossy(name);
        let entry = match shown.as_ref() {
            FLEET_CYCLES => None,
            scenario => hostile_entry(row, scenario)?,
        };
        let required = match entry {
            Some(entry) => member(entry, "credit", Entry(&shown))?,
            None => &pass,
        };
        let (credit, _) = own
            .split_once(';')
            .expect("a held value holds its credit word ahead of `; digest `");
        if !is(required, credit) {
            reasons.push(text!(
                holder(None),
                " reports credit ",
                credit,
                " for ",
                shown.as_ref(),
                " root ",
                root.to_string(),
                ", the row requires ",
                python::str_of(required)
            ));
        }
    }
    for label in FLEET_PROCESSES.map(Some) {
        for name in &wanted {
            let (Some([expected]), Some([reported])) = (
                held.get(&(None, *name)).map(Vec::as_slice),
                held.get(&(label, *name)).map(Vec::as_slice),
            ) else {
                continue;
            };
            if reported != expected {
                reasons.push(Text::from(format!(
                    "{} reports {reported} for {} root {root}, the lane's process {expected}",
                    holder(label),
                    String::from_utf8_lossy(name)
                )));
            }
        }
    }
    Ok(())
}

/// `within` holds for `reached`, the names a run line holds, where each is a name of `declared`, the
/// situations the run's scenario requires, and `reached` holds none more often than `declared` does.
fn within(reached: &[&str], declared: &[Value]) -> bool {
    let mut left: Vec<&Value> = declared.iter().collect();
    reached.iter().all(|name| {
        let at = left.iter().position(|held| is(held, name));
        at.map(|at| left.swap_remove(at)).is_some()
    })
}

/// `situation_reasons` adds the reasons the situations line disagrees with `reaching`, which holds for
/// each situation a run line names the count of the places the run lines name it in: one
/// reason for a line with an item outside its form, and otherwise one for each name, in the names'
/// order, that the line names more than once, that it counts other than those places, that it names
/// while no run line names it, also at a count of zero, or
/// that it lacks while a run line names it. It copies a name into the reason that names it and nowhere
/// else, and asks that reason's memory in one piece.
fn situation_reasons(line: &Text, reaching: &BTreeMap<&str, u64>, reasons: &mut Vec<Text>) {
    let Some(items) = items_of(line, FLEET_SITUATIONS) else {
        reasons.push(Text::from(
            "the situations line holds an item outside its form",
        ));
        return;
    };
    let mut counted: BTreeMap<&str, (u32, usize)> = BTreeMap::new();
    for (name, count) in &items {
        counted.entry(name).or_insert((*count, 0)).1 += 1;
    }
    let names: BTreeSet<&str> = counted.keys().chain(reaching.keys()).copied().collect();
    for name in names {
        let reached = reaching.get(name);
        // The word `runs` in the two reasons below counts the places in which the run lines name the
        // situation, as `reaching` holds them: a run line that names it twice counts twice.
        let runs = reached.copied().unwrap_or(0);
        let reason = |before: &str, after: String| {
            let mut reason = String::with_capacity(before.len() + name.len() + after.len());
            reason.extend([before, name, after.as_str()]);
            Text::from(reason)
        };
        match counted.get(name) {
            Some((count, 1)) if reached.is_some() && u64::from(*count) == runs => {}
            Some((count, 1)) => reasons.push(reason(
                &format!("the situations line counts {count} of "),
                format!(", {runs} runs reach it"),
            )),
            Some((_, times)) => reasons.push(reason(
                "the situations line names ",
                format!(" {times} times"),
            )),
            None => reasons.push(reason(
                "the situations line lacks ",
                format!(", {runs} runs reach it"),
            )),
        }
    }
}

/// `hostile_reason` returns the reason a hostile run line disagrees with its entry `want`, or `None`
/// where it agrees; a `want` of `None` gives the reason of the required outcome. Beside the reason it
/// returns the situations the entry names where the run ends under the entry's profile in its credit,
/// and `None` for every other run.
fn hostile_reason<'a>(
    want: Option<&'a Object>,
    name: &str,
    run: &str,
    profile: &str,
    credit: &str,
    required: u32,
    verdicts: &str,
) -> Result<(Option<Text>, Option<&'a [Value]>), Error> {
    let owner = Entry(name);
    let want = match want {
        Some(want)
            if is(member(want, "profile", &owner)?, profile)
                && is(member(want, "credit", &owner)?, credit) =>
        {
            want
        }
        _ => {
            let reason =
                format!("{run} ends in credit {credit} under {profile}, not its required outcome");
            return Ok((Some(Text::from(reason)), None));
        }
    };
    let situations = situation_names(member(want, "situations", &owner)?, &owner)?;
    let named = |reason: Option<Text>| Ok((reason, Some(situations)));
    if required as usize != situations.len() {
        return named(Some(text!(
            run,
            " requires ",
            required.to_string(),
            " situations, the row ",
            situations.len().to_string()
        )));
    }
    let found: Vec<Option<(&str, &str)>> = verdicts
        .split("; ")
        .map(|verdict| {
            FLEET_VERDICT.captures(verdict).map(|found| {
                let (_, [name, word]) = found.extract();
                (name, word)
            })
        })
        .collect();
    let names = found
        .iter()
        .map(|verdict| verdict.map_or(Value::Null, |(name, _)| Value::String(Text::from(name))));
    let names = Value::Array(names.collect());
    let failed = found
        .iter()
        .flatten()
        .map(|(_, word)| *word)
        .find(|word| word.starts_with("FAIL "));
    let wanted = member(want, "verdicts", &owner)?;
    if !equal(&names, wanted) {
        return named(Some(text!(
            run,
            " judges ",
            repr(&names),
            ", the row ",
            python::str_of(wanted)
        )));
    }
    if failed == credit.starts_with("FAIL ").then_some(credit) {
        return named(None);
    }
    let fails = failed.map_or_else(
        || "no verdict".to_owned(),
        |word| format!("a verdict by {word}"),
    );
    named(Some(Text::from(format!(
        "{run} fails {fails}, not by its credit {credit}"
    ))))
}

/// `count_reasons` adds the reasons the count line's legal count, hostile count, first root and last root
/// disagree with the run lines: `legal` counts the legal lines, and `hostile` the hostile lines of each
/// scenario and root.
fn count_reasons(
    row: &Value,
    [named_legal, named_hostile, first, last]: [u32; 4],
    legal: usize,
    hostile: &BTreeMap<(String, u32), usize>,
    reasons: &mut Vec<Text>,
) -> Result<(), Error> {
    let runs = hostile.values().sum::<usize>();
    if (named_legal as usize, named_hostile as usize) != (legal, runs) {
        reasons.push(Text::from(format!(
            "the count line names {named_legal} legal and {named_hostile} hostile runs, the lines {legal} and {runs}"
        )));
    }
    let table = member_of(row, "hostile")?;
    // Each run of `hostile` passed `hostile_entry`, which faults on a `hostile` table other than an
    // object, so `listed` reads an object wherever `hostile` holds a run.
    let listed = |name: &str| matches!(table, Value::Object(object) if object.get(name).is_some());
    let stray: Vec<(&str, u32)> = hostile
        .iter()
        .filter(|((name, root), count)| {
            **count != 1 || !listed(name) || !(first..=last).contains(root)
        })
        .map(|((name, root), _)| (name.as_str(), *root))
        .take(8)
        .collect();
    let size = python::len(table).ok_or_else(|| unreadable("the row's `hostile`", Some(table)))?;
    let wanted = size as i128 * (i128::from(last) - i128::from(first) + 1);
    if !stray.is_empty() || hostile.len() as i128 != wanted {
        let shown = pairs(&stray);
        reasons.push(Text::from(format!(
            "{} hostile runs, {shown} among those repeated or outside roots {first} to {last}, where the row's hostile scenarios need {wanted}",
            hostile.len()
        )));
    }
    Ok(())
}

/// `judged_table` maps each scenario that a group of `judged` names by a string to the group's `verdicts`
/// and to the situations it names. A later group's scenario replaces an earlier group's; a scenario that
/// is a number, a boolean or null stands for no run line's scenario.
fn judged_table(row: &Value) -> Result<HashMap<Text, (&Value, &[Value])>, Error> {
    let groups: &[Value] = match member_of(row, "judged")? {
        Value::Array(items) => items,
        Value::String(text) if text.is_empty() => &[],
        Value::Object(object) if object.is_empty() => &[],
        other => return Err(unreadable("the row's `judged`", Some(other))),
    };
    let mut table = HashMap::new();
    for group in groups {
        let Value::Object(group) = group else {
            return Err(unreadable("a group of `judged`", Some(group)));
        };
        let scenarios = member(group, "scenarios", "a group of `judged`")?;
        let names: Box<dyn Iterator<Item = Result<Option<Text>, &Value>>> = match scenarios {
            Value::Array(items) => Box::new(items.iter().map(|name| match name {
                Value::String(name) => Ok(Some(name.clone())),
                Value::Array(_) | Value::Object(_) => Err(name),
                _ => Ok(None),
            })),
            Value::Object(object) => Box::new(object.iter().map(|(key, _)| Ok(Some(key.clone())))),
            Value::String(text) => Box::new(
                text.code_points()
                    .map(|code| Ok(Text::from_code_points([code]))),
            ),
            other => return Err(unreadable("the `scenarios` of a group", Some(other))),
        };
        if !python::truthy(scenarios) {
            continue;
        }
        // `verdicts` and `situations` give the same value or the same fault for every name of the group,
        // so one read before its first name stands for a read at each name. The read stands ahead of the
        // refusal of a name: a group that lacks a member faults on the member whatever its first name is.
        let verdicts = member(group, "verdicts", "a group of `judged`")?;
        let situations = member(group, "situations", "a group of `judged`")?;
        let situations = situation_names(situations, "a group of `judged`")?;
        for name in names {
            match name {
                Ok(Some(name)) => {
                    table.insert(name, (verdicts, situations));
                }
                Ok(None) => {}
                Err(name) => return Err(unreadable("a scenario of a group", Some(name))),
            }
        }
    }
    Ok(table)
}

/// `situation_names` reads the situations that a group or an entry, `owner`, names: a list of strings.
/// A value that is no list faults as `situations` of `owner`, and a list's first item that is no
/// string as a situation name of `owner`, each with the type that stands there.
fn situation_names(situations: &Value, owner: impl fmt::Display) -> Result<&[Value], Error> {
    let Value::Array(names) = situations else {
        let what = format!("`situations` of {owner}");
        return Err(unreadable(&what, Some(situations)));
    };
    match names.iter().find(|name| !matches!(name, Value::String(_))) {
        None => Ok(names),
        Some(other) => Err(unreadable(
            &format!("a situation name of {owner}"),
            Some(other),
        )),
    }
}

/// `is` holds for a `value` that is the string `text`.
fn is(value: &Value, text: &str) -> bool {
    matches!(value, Value::String(found) if *found == text)
}

fn hostile_entry<'a>(row: &'a Value, name: &str) -> Result<Option<&'a Object>, Error> {
    let table = member_of(row, "hostile")?;
    let Value::Object(entries) = table else {
        return Err(unreadable("the row's `hostile`", Some(table)));
    };
    match entries.get(name) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Object(entry)) => Ok(Some(entry)),
        Some(other) => Err(unreadable(&Entry(name).to_string(), Some(other))),
    }
}

/// `Entry` writes the owner of a hostile entry's members in a fault sentence.
struct Entry<'a>(&'a str);

impl fmt::Display for Entry<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "the hostile entry {}", self.0)
    }
}

pub(super) fn member_of<'a>(row: &'a Value, key: &str) -> Result<&'a Value, Error> {
    match row {
        Value::Object(row) => member(row, key, "the row"),
        other => Err(unreadable("the row", Some(other))),
    }
}

pub(super) fn member<'a>(
    object: &'a Object,
    key: &str,
    owner: impl fmt::Display,
) -> Result<&'a Value, Error> {
    object
        .get(key)
        .ok_or_else(|| unreadable(&format!("`{key}` of {owner}"), None))
}

pub(super) fn unreadable(what: &str, found: Option<&Value>) -> Error {
    Error::Fault(match found {
        None => text!("the judge cannot read ", what, ": it is absent"),
        Some(value) => text!(
            "the judge cannot read ",
            what,
            ": it is of type ",
            python::type_name(value)
        ),
    })
}

/// `pairs` writes a list of pairs as Python writes a list of tuples: `[('foreign', 2), ('stall', 17)]`.
fn pairs(items: &[(&str, u32)]) -> String {
    let written: Vec<String> = items
        .iter()
        .map(|(name, root)| format!("({}, {root})", Text::from(*name).repr()))
        .collect();
    format!("[{}]", written.join(", "))
}

#[cfg(test)]
#[path = "fleet_scenarios_tests.rs"]
pub(super) mod tests;
