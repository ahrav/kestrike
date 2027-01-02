//! `judge_rows` returns the verdict of each row of a qualified lane from the lane's run output: the row's
//! id and kind, whether the run credits it, and the reasons it does not.
//!
//! [`test_outputs`] gives a case of the run its output lines. A carriage return, a
//! line feed and a carriage return with a line feed behind it each end a line, so no line holds
//! either. A header line, a
//! `test result:` line and a `running N tests` banner end the case in progress and drop the lines
//! waiting for an outcome. A case's outcome on its start line takes the waiting lines where the lane's
//! target runs its own harness, which prints a case's lines ahead of its outcome, and takes none where
//! the target runs libtest. A case that starts and prints its outcome alone on a later line takes the
//! text behind its start and the lines up to its last such outcome; a start with no outcome gives its
//! case nothing. [`libtest_lane`] tells the two kinds of target apart by [`custom_harnesses`], the
//! `[[test]]` targets with `harness = false` in the manifest of the lane's crate.
//!
//! A row's lines are the lines of its `tests`, in the order of that list. [`judge_rows`] adds a reason
//! for the tests that no summary records as `ok`, for those recorded more than once, for a `bound` or a
//! witness that other than one line matches, and for the members that the `member` pattern's group 1
//! names on no line, outside `members`, or on more than one line. Those rules search the joined lines
//! of the row's tests, so a row of more than one test names in `printed`, an object from a test to the
//! patterns of the lines that test prints, which test prints which line. For a row that holds the
//! member, [`judge_rows`] adds a reason for a test that prints a line that a pattern of another test
//! matches and none of its own, and for a test that prints a line that one of those rules takes and
//! that the patterns of no test, or of more than one, match. The `fleet-scenarios` row names two tests
//! and holds no such map: its fleet judge reads each test's own lines. It then adds the reasons of the
//! row's fleet judge, for each id of [`FLEET_JUDGES`]:
//! [`judge_fleet_scenarios`](super::judge_fleet_scenarios),
//! [`judge_fleet_cycles`] or [`judge_fleet_cycle_set`]. The judge of the `fleet-scenarios` row takes
//! each test of the row with its own lines, and the two cycle judges the row's lines. Of the rules
//! that read a case's lines, one reads more: the judge of the `fleet-scenarios` row takes a digest
//! row untrimmed as well, with the blanks that stand ahead of it and behind it in the text that
//! [`judge_rows`] is given, and the
//! documentation of `digest_reasons` in its module states when and how it compares that text;
//! [`judge_rows`] hands that text
//! to that judge beside the lines and to no other rule. The selector's command and the receipts'
//! verifier give [`judge_rows`] a run as the selector's reader reads it: the reader takes a
//! terminal's colour sequences out, and a line of the text ends at each boundary of
//! [`Text::splitlines`], so an untrimmed row is the line the worker printed only where the run
//! holds neither inside it. It searches a
//! line with [`Pattern`], and
//! compiles a pattern when the row has a line to search, so a row with no line reports each pattern
//! unmatched whatever its text.
//!
//! The row `fleet-replay` credits the lines its patterns name and repeats no comparison that its
//! case makes itself: its member lines are the digests that the lane's own process
//! prints for its pinned runs, and its witness is the one sentence of the second case, that two
//! fresh processes reported the pinned digests alike. Where the second case passes, the lane prints
//! its one sentence and no pinned line of a fresh process, so the row credits the local run's digests
//! and that sentence. The second case compares each fresh process's lines with the pinned lines that
//! it computes itself, and not with the lines that the first case printed.
//!
//! [`test_outputs`], [`judge_rows`] and the two cycle judges return [`Error::Fault`] for a line that
//! holds a lone surrogate. [`judge_rows`], [`libtest_lane`] and [`judge_fleet_cycle_set`] return it for
//! a lane, row or member that its rule cannot read. The error message identifies the line by its
//! number from 1, or the value and either its type or that it is absent. A pattern that is no string
//! or lies outside the grammar of [`Pattern`], a search that exceeds the matcher's step limit and a
//! `member` pattern without a capturing group are faults where the row has a line to search. The gap
//! list of the census line is JSON as [`json::parse`] reads it: nesting past [`json::MAX_DEPTH`] and
//! an integer of more than [`json::MAX_INTEGER_DIGITS`] digits make the list unreadable, which the
//! reason writes as `None`. A reason writes a test, a pattern, a member name and the gap list as
//! [`python::repr`] writes them, with a code point that Unicode 13.0 leaves unassigned written as it
//! is.

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;
use std::sync::LazyLock;

use regex::{Captures, Regex};
use toml::Spanned;
use toml::de::{DeTable, DeValue};

use super::fleet_scenarios::{
    Printed, Untrimmed, closing_line, counts_of, digest_row, digits, judge_run, member, member_of,
    unreadable,
};
use super::input::{read_verbatim, refused};
use super::summaries::{FINISHED, OUTCOME, STARTED, Summary, target_of};
use super::{Error, Group, Match, Pattern, StepsExceeded, members_of};
use crate::classes::compiled;
use crate::json::{self, Object, Value};
use crate::python;
use crate::research_artifacts::on_stack;
use crate::text::{LONE_RETURN, Text, is_space, lone_return, strip_str, text};

/// The host rounds for which the drawn cycles' link delay holds a pair of hosts delayed. A root line
/// of the delay set lists the rounds each of its delays held, each at least this many.
pub const FLEET_LINK_ROUNDS: u64 = 40;

/// The rounds one run of the drawn cycles draws. Each set's closing line names this count, and a
/// root line fails the fault-count check when it draws more faults than this.
pub const FLEET_CYCLE_ROUNDS: u64 = 16;

/// The count of zones in the layout the drawn cycles run on. One run draws at most this many
/// control-plane outages.
pub const FLEET_CYCLE_ZONES: u64 = 2;

/// Each zone in the drawn cycles of the reconcilers set has this many reconcilers, and a root line of
/// that set ticks every reconciler of every zone.
pub const FLEET_CYCLE_RECONCILERS: u64 = 2;

/// The hosts of one zone that own a shard when a run of the drawn cycles boots, in the layout the
/// cycles run on. A round of a kind of [`FLEET_CYCLE_HANDED`] uses one such host up, in either zone,
/// and so does the round of [`FLEET_CYCLE_LOSS`].
const FLEET_CYCLE_OWNERS: u64 = 3;

/// The hosts of one zone in the layout the drawn cycles run on. A round of a zone's loss crashes each
/// of them.
const FLEET_CYCLE_ZONE_HOSTS: u64 = 6;

/// The ids of the rows a fleet judge reads, beside the rules every row holds.
pub const FLEET_JUDGES: [&str; 5] = [
    "fleet-scenarios",
    "fleet-cycles",
    "fleet-cycles-delay",
    "fleet-cycles-errors",
    "fleet-cycles-reconcilers",
];

const FLEET_CYCLE_LINE: &str = "fleet: cycles root ";
const FLEET_CYCLE_CENSUS_LINE: &str = "fleet: cycles census: ";
const FLEET_CYCLE_COMPOSED: &str = "fleet: cycles composed: ";
const FLEET_CYCLE_COUNT: &str = "fleet: cycles: ";

/// The most rounds of a kind that one run of the drawn cycles draws: one zone loss, one volume loss
/// and one control-plane outage a zone.
const FLEET_CYCLE_MOST: [(&str, u64); 3] = [
    ("zone-loss", 1),
    ("volume-loss-released", 1),
    ("control-plane-outage", FLEET_CYCLE_ZONES),
];

/// The kinds whose round hands every shard of one host to its standbys: a host's loss, pause or
/// isolation, a device stall, and a restart whose bump reply is unknown. The draw gives such a round
/// a host that owns a shard and whose every shard has a standby, and a shard gets no standby again,
/// so one run draws at most one such round for each host that owns a shard at boot:
/// [`FLEET_CYCLE_OWNERS`] in each of [`FLEET_CYCLE_ZONES`] zones. The judge holds the five kinds and
/// [`FLEET_CYCLE_LOSS`] to that count together, which holds each of them to it as well.
const FLEET_CYCLE_HANDED: [&str; 5] = [
    "host-loss",
    "host-pause",
    "host-isolation",
    "device-stall",
    "host-restart-unknown-reply",
];

/// The kind whose round takes one of the places of [`FLEET_CYCLE_HANDED`]: a released volume's loss.
/// The draw gives it a shard whose boot tenure no round ended, so no earlier round handed the shards
/// of that shard's boot owner over, and behind the loss it gives no host round a host of the loss's
/// zone, where that owner stands. The owner so gives no round of [`FLEET_CYCLE_HANDED`] in its run.
const FLEET_CYCLE_LOSS: &str = "volume-loss-released";

/// The hosts that a round of a kind crashes, for each kind whose round crashes one: the one host that
/// a restart or a loss targets, and each host of the zone that a zone's loss targets. A round of any
/// other kind crashes none. The worker credits a run whose crashes are those its drawn kinds define
/// and sums the runs' crashes in its totals line, so the kinds of the composed line, each weighted by
/// this table, count the crashes of the totals line.
const FLEET_CYCLE_CRASHED: [(&str, u64); 6] = [
    ("host-restart", 1),
    ("host-loss", 1),
    ("host-restart-store-outage", 1),
    ("host-restart-unknown-reply", 1),
    ("host-loss-unknown-takeover", 1),
    ("zone-loss", FLEET_CYCLE_ZONE_HOSTS),
];

/// The sites the crash-window census requires, as its gap list names them.
const FLEET_CYCLE_SITES: [&str; 2] = [
    "HostOrDevice/qualified-persistence",
    "HostOrDevice/external-response-observation",
];

/// A run line of the drawn cycles that passed under the legal profile; group 1 holds its verdicts.
/// Each pattern that ends in `\n?\z` holds its form to the line's end or to one final line feed.
static FLEET_CYCLE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Afleet: cycles root [0-9]+ profile legal: (.*); credit pass; situations [0-9]+ of [0-9]+; identity [0-9a-f]{16}\n?\z",
    )
});

static FLEET_CYCLE_CENSUS: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Afleet: cycles census: covered ([0-9]{1,9}) gap ([0-9]{1,9}) undecided [0-9]+ not-required [0-9]+; gaps (\[.*\])\n?\z",
    )
});

static FLEET_CYCLE_TOTALS: LazyLock<Regex> = LazyLock::new(|| {
    compiled(
        r"\Afleet: cycles: ([0-9]{1,9}) runs of ([0-9]{1,9}) rounds passed and replayed; .*; untouched shards passed in ([0-9]{1,9}) runs; ",
    )
});

/// The line a harness prints before a target's first case.
static BANNER: LazyLock<Regex> = LazyLock::new(|| compiled(r"\Arunning [0-9]+ tests?\z"));

/// One set of the drawn cycles that runs under one change, with the forms of its lines.
struct CycleSet {
    id: &'static str,
    prefix: &'static str,
    /// A root line: group 1 is the root, and each later group is a count, or under the name `held`
    /// a comma-separated list of counts that may be empty. The brackets sit outside `held`.
    root: Regex,
    /// The closing line: group 1 is the count of runs, and each later group is a total.
    closing: Regex,
    /// Whether a root's counts and its `held` list keep the set's rule.
    keeps: fn(&[u32], &[u32]) -> bool,
    /// The place among a root's counts of the faults it drew, which [`FLEET_CYCLE_ROUNDS`] bounds.
    drawn: usize,
    /// The places among a root's counts that the closing line's totals sum, in the totals' order.
    summed: &'static [usize],
    /// The places among the closing line's totals that are at least 1.
    nonzero: &'static [usize],
}

static FLEET_CYCLE_SETS: LazyLock<[CycleSet; 3]> = LazyLock::new(|| {
    let count = "([0-9]{1,9})";
    let counts = r"\[(?P<held>(?:[0-9]{1,9}(?:, [0-9]{1,9})*)?)\]";
    let identity = r"identity [0-9a-f]{16}\n?\z";
    let rounds = FLEET_CYCLE_ROUNDS;
    [
        CycleSet {
            id: "fleet-cycles-delay",
            prefix: "fleet: cycles-delay",
            root: compiled(&format!(
                r"\Afleet: cycles-delay root {count}: credit pass; link delays {count}; delayed rounds {count} messages {count}; rounds by delay {counts}; {identity}"
            )),
            closing: compiled(&format!(
                r"\Afleet: cycles-delay: {count} runs of {rounds} rounds under link delays passed and replayed; link delays {count}; delayed rounds {count}; messages sent under a delay {count}\n?\z"
            )),
            keeps: delay_keeps,
            drawn: 0,
            summed: &[0, 1, 2],
            nonzero: &[0, 1, 2],
        },
        CycleSet {
            id: "fleet-cycles-errors",
            prefix: "fleet: cycles-errors",
            root: compiled(&format!(
                r"\Afleet: cycles-errors root {count}: credit pass; error windows {count}; failed commands {count}; {identity}"
            )),
            closing: compiled(&format!(
                r"\Afleet: cycles-errors: {count} runs of {rounds} rounds under device-error windows passed and replayed; error windows {count}; failed commands {count}\n?\z"
            )),
            keeps: errors_keep,
            drawn: 0,
            summed: &[0, 1],
            nonzero: &[0, 1],
        },
        CycleSet {
            id: "fleet-cycles-reconcilers",
            prefix: "fleet: cycles-reconcilers",
            root: compiled(&format!(
                r"\Afleet: cycles-reconcilers root {count}: credit pass; reconcilers ticked {count}; reconciler faults {count} reached {count}; {identity}"
            )),
            closing: compiled(&format!(
                r"\Afleet: cycles-reconcilers: {count} runs of {rounds} rounds on two reconcilers a zone passed and replayed; reconciler faults {count}, each reaching its named reconciler\n?\z"
            )),
            keeps: reconcilers_keep,
            drawn: 1,
            summed: &[1],
            nonzero: &[0],
        },
    ]
});

/// Each drawn delay held its own window for at least [`FLEET_LINK_ROUNDS`] rounds, the windows sum to
/// the delayed rounds, and the run sent a message under a delay; a run that drew no delay delayed
/// neither a round nor a message and lists no window.
fn delay_keeps(counts: &[u32], held: &[u32]) -> bool {
    let (drawn, rounds, messages) = (counts[0], counts[1], counts[2]);
    if drawn == 0 {
        return rounds == 0 && messages == 0 && held.is_empty();
    }
    held.len() as u64 == u64::from(drawn)
        && held
            .iter()
            .all(|&window| u64::from(window) >= FLEET_LINK_ROUNDS)
        && held.iter().map(|&window| u64::from(window)).sum::<u64>() == u64::from(rounds)
        && messages > 0
}

fn errors_keep(counts: &[u32], _held: &[u32]) -> bool {
    let (windows, commands) = (counts[0], counts[1]);
    if windows == 0 {
        commands == 0
    } else {
        commands >= 1
    }
}

fn reconcilers_keep(counts: &[u32], _held: &[u32]) -> bool {
    let (ticked, faults, reached) = (counts[0], counts[1], counts[2]);
    u64::from(ticked) == FLEET_CYCLE_RECONCILERS * FLEET_CYCLE_ZONES && reached == faults
}

/// `crashes_of` reads the crashes that `totals`, a totals line, counts: the count of the one field
/// `crashes N` among the fields that `; ` parts, with N of one to nine ASCII digits. A line that
/// holds no such field, or more than one, counts none.
fn crashes_of(totals: &str) -> Option<u32> {
    let mut counts = totals.split("; ").filter_map(|field| {
        let count = field.strip_prefix("crashes ")?;
        let read =
            (1..=9).contains(&count.len()) && count.bytes().all(|byte| byte.is_ascii_digit());
        read.then(|| digits(count))
    });
    let first = counts.next()?;
    counts.next().is_none().then_some(first)
}

/// `readable` returns each line as a `str`, in order.
///
/// # Errors
///
/// [`Error::Fault`] names the first line that holds a lone surrogate, by its number from 1.
fn readable(lines: &[Text]) -> Result<Vec<&str>, Error> {
    lines
        .iter()
        .enumerate()
        .map(|(at, line)| {
            line.to_str().ok_or_else(|| {
                Error::Fault(Text::from(format!(
                    "the judge cannot read line {}: it holds a lone surrogate",
                    at + 1
                )))
            })
        })
        .collect()
}

/// # Panics
///
/// `scalar` panics for a line that holds a surrogate. Its callers pass lines that [`readable`]
/// accepted.
fn scalar(line: &Text) -> &str {
    line.to_str().expect("each line passed the surrogate check")
}

fn bracketed(items: impl IntoIterator<Item = String>) -> String {
    format!("[{}]", items.into_iter().collect::<Vec<_>>().join(", "))
}

/// `judge_fleet_cycles` returns the reasons that `lines`, the output lines of the `fleet-cycles` row's
/// own tests, disagree, in this order: the count of root-prefixed lines that fail to match a passing
/// legal run; a duplicate totals line; a duplicate composed line; a totals line whose `runs` differs
/// from the count of matching root lines, or whose untouched passes differ from the count of those
/// lines with the verdict `untouched shards pass`; composed kinds with a missing item count or a
/// count sum unequal to `runs * rounds`; a [`FLEET_CYCLE_MOST`] kind whose total count exceeds `runs`
/// times its per-run limit; on a line whose sum stands, the kinds of [`FLEET_CYCLE_HANDED`] and
/// [`FLEET_CYCLE_LOSS`] whose counts together exceed `runs` times the hosts that own a shard at boot,
/// and the kinds of [`FLEET_CYCLE_CRASHED`] whose rounds crash another count of hosts than the
/// crashes the totals line counts ([`crashes_of`]); a duplicate census line;
/// and a census whose `covered + gap` differs from
/// `FLEET_CYCLE_SITES.len()`, or whose gap list is unreadable, holds a count of items other than
/// `gap`, or names a count of required sites other than `gap`. The totals and composed content checks
/// require one totals line that matches `FLEET_CYCLE_TOTALS`. The composed content checks also require
/// exactly one composed line. Census content checks apply only to one line that matches
/// `FLEET_CYCLE_CENSUS`.
///
/// # Errors
///
/// [`Error::Fault`] names the first line that holds a lone surrogate, by its number from 1.
pub fn judge_fleet_cycles(lines: &[Text]) -> Result<Vec<Text>, Error> {
    let read = readable(lines)?;
    let (mut judged, mut untouched, mut unread) = (0usize, 0usize, 0usize);
    for line in &read {
        match FLEET_CYCLE.captures(line) {
            Some(found) => {
                judged += 1;
                if found[1]
                    .split("; ")
                    .any(|verdict| verdict == "untouched shards pass")
                {
                    untouched += 1;
                }
            }
            None if line.starts_with(FLEET_CYCLE_LINE) => unread += 1,
            None => {}
        }
    }
    let mut reasons = Vec::new();
    if unread > 0 {
        reasons.push(Text::from(format!(
            "{unread} cycles lines are outside the form of a passing legal run"
        )));
    }
    let totals = closing_line(lines, FLEET_CYCLE_COUNT, &mut reasons).and_then(|line| {
        let line = scalar(line);
        let found = FLEET_CYCLE_TOTALS.captures(line)?;
        Some(([1, 2, 3].map(|at| digits(&found[at])), crashes_of(line)))
    });
    let composed = closing_line(lines, FLEET_CYCLE_COMPOSED, &mut reasons);
    if let Some(([runs, rounds, passed], crashes)) = totals {
        if (runs as usize, passed as usize) != (judged, untouched) {
            reasons.push(Text::from(format!(
                "the totals line names {runs} runs and {passed} untouched passes, the lines {judged} and {untouched}"
            )));
        }
        if let Some(composed) = composed {
            composed_reasons(composed, (runs, rounds, crashes), &mut reasons);
        }
    }
    let census = closing_line(lines, FLEET_CYCLE_CENSUS_LINE, &mut reasons)
        .and_then(|line| FLEET_CYCLE_CENSUS.captures(scalar(line)));
    if let Some(census) = census {
        reasons.extend(census_reason(&census));
    }
    Ok(reasons)
}

/// `composed_reasons` appends a reason when the composed counts lack a sum or their sum differs from
/// `runs * rounds`. For each [`FLEET_CYCLE_MOST`] kind, the limit across all matching items is `runs`
/// times its per-run limit. On a line whose sum stands, the limit of the kinds of
/// [`FLEET_CYCLE_HANDED`] and of [`FLEET_CYCLE_LOSS`] together is `runs` times [`FLEET_CYCLE_OWNERS`]
/// times [`FLEET_CYCLE_ZONES`], and the rounds of the kinds of [`FLEET_CYCLE_CRASHED`], each counted
/// once for each host it crashes, are as many as `crashes`, the crashes the totals line counts; a
/// totals line that counts none gives that reason too. A line of another sum is refused for its sum.
///
/// The worker adds the line up from each run's drawn kinds, and no run line names them. The totals
/// line's crashes are the one other count the judge holds the kinds to, and they weigh the kinds of
/// [`FLEET_CYCLE_CRASHED`] alone. A round moved between two kinds of one weight that stand on the
/// same side of each bound gives no reason: between two kinds of [`FLEET_CYCLE_HANDED`] that crash
/// the same count of hosts, or between two kinds the draw leaves unbounded that crash none. With the
/// row's witness, which asks each kind above zero, the row credits that each kind was reached and
/// that the kinds keep those bounds and that sum of crashes, and not how the rounds split among the
/// kinds inside them.
fn composed_reasons(
    composed: &Text,
    (runs, rounds, crashes): (u32, u32, Option<u32>),
    reasons: &mut Vec<Text>,
) {
    let counted = counts_of(composed, FLEET_CYCLE_COMPOSED)
        .map(|counts| counts.into_iter().map(u128::from).sum::<u128>());
    let stands = counted == Some(u128::from(runs) * u128::from(rounds));
    if !stands {
        let counted = counted.map_or_else(|| "None".to_owned(), |sum| sum.to_string());
        reasons.push(Text::from(format!(
            "the composed kinds count {counted} rounds, {runs} runs of {rounds} rounds"
        )));
    }
    if counted.is_none() {
        return;
    }
    let line = scalar(composed);
    let drawn = |kind: &str| -> u128 {
        line[FLEET_CYCLE_COMPOSED.len()..]
            .split(", ")
            .filter_map(|item| item.rsplit_once(' '))
            .filter(|(named, _)| *named == kind)
            .map(|(_, count)| u128::from(digits(count)))
            .sum()
    };
    let over: Vec<&str> = FLEET_CYCLE_MOST
        .iter()
        .filter(|(kind, most)| drawn(kind) > u128::from(*most) * u128::from(runs))
        .map(|(kind, _)| *kind)
        .collect();
    if !over.is_empty() {
        let over = bracketed(over.iter().map(|kind| Text::from(*kind).repr()));
        reasons.push(Text::from(format!(
            "the composed kinds {over} count more rounds than the {runs} runs draw at most"
        )));
    }
    let placed = FLEET_CYCLE_HANDED
        .iter()
        .map(|kind| drawn(kind))
        .sum::<u128>()
        + drawn(FLEET_CYCLE_LOSS);
    let most = u128::from(FLEET_CYCLE_OWNERS * FLEET_CYCLE_ZONES) * u128::from(runs);
    if stands && placed > most {
        let kinds = FLEET_CYCLE_HANDED.iter().chain([&FLEET_CYCLE_LOSS]);
        let kinds = bracketed(kinds.map(|kind| Text::from(*kind).repr()));
        reasons.push(Text::from(format!(
            "the composed kinds {kinds} count {placed} rounds together, more than the {most} that {runs} runs draw at most"
        )));
    }
    let crashed: u128 = FLEET_CYCLE_CRASHED
        .iter()
        .map(|(kind, hosts)| drawn(kind) * u128::from(*hosts))
        .sum();
    if stands && crashes.map(u128::from) != Some(crashed) {
        let counted = crashes.map_or_else(|| "None".to_owned(), |count| count.to_string());
        reasons.push(Text::from(format!(
            "the composed kinds crash {crashed} hosts, the totals line counts {counted} crashes"
        )));
    }
}

/// `census_reason` returns `None` when `covered + gap` equals the required site count and the gap
/// list contains exactly `gap` distinct required sites and nothing else. A [`json::parse`] error
/// produces a reason that displays the gap list as `None`, even when `gap` is zero.
fn census_reason(census: &Captures<'_>) -> Option<Text> {
    let (covered, gap) = (digits(&census[1]), digits(&census[2]));
    let gaps = json::parse(&census[3]).ok();
    let listed = matches!(&gaps, Some(Value::Array(items)) if {
        let required = FLEET_CYCLE_SITES
            .iter()
            .filter(|site| {
                items
                    .iter()
                    .any(|item| matches!(item, Value::String(name) if *name == **site))
            })
            .count();
        items.len() == gap as usize && required == gap as usize
    });
    if u64::from(covered) + u64::from(gap) == FLEET_CYCLE_SITES.len() as u64 && listed {
        return None;
    }
    let gaps = gaps.map_or_else(|| "None".to_owned(), |gaps| python::repr(&gaps));
    Some(Text::from(format!(
        "the census places {covered} covered and {gap} gap of {} sites and lists gaps {gaps}",
        FLEET_CYCLE_SITES.len()
    )))
}

/// `cycle_counts` returns the counts behind the root of a root line that `form` matched, and the
/// items of its `held` group.
fn cycle_counts(form: &Regex, found: &Captures<'_>) -> (Vec<u32>, Vec<u32>) {
    let (mut counts, mut held) = (Vec::new(), Vec::new());
    for (name, group) in form.capture_names().zip(found.iter()).skip(2) {
        let group = group
            .expect("every group of a root line's form takes part in its match")
            .as_str();
        match name {
            Some(_) => held.extend(
                group
                    .split(", ")
                    .filter(|item| !item.is_empty())
                    .map(digits),
            ),
            None => counts.push(digits(group)),
        }
    }
    (counts, held)
}

/// `judge_fleet_cycle_set` returns the reasons that `lines`, the output lines of the row's own tests,
/// disagree with the set of the drawn cycles that `row`'s `id` names. The set's lines start with its
/// prefix followed by a blank, a colon or the line's end. The reasons, in order: the count of the
/// set's lines that neither match the root form nor start with the prefix and a colon; the roots
/// whose drawn faults exceed [`FLEET_CYCLE_ROUNDS`] or whose counts fail the set's rule; a duplicate
/// closing line; a missing closing line; one closing line that fails to match the closing form; a
/// closing line whose `runs` differs from the count of root lines or whose totals differ from the
/// sums of the root counts; and a closing line with a total below 1 at a place of the set's `nonzero`.
///
/// # Errors
///
/// [`Error::Fault`] names the first line that holds a lone surrogate, by its number from 1; a `row`
/// that is no object or holds no `id`; and an `id` that names no set of the drawn cycles.
pub fn judge_fleet_cycle_set(row: &Value, lines: &[Text]) -> Result<Vec<Text>, Error> {
    let read = readable(lines)?;
    let id = member_of(row, "id")?;
    let set = FLEET_CYCLE_SETS
        .iter()
        .find(|set| matches!(id, Value::String(name) if *name == set.id))
        .ok_or_else(|| {
            Error::Fault(Text::from(format!(
                "the judge cannot read `id` of the row: {} names no set of the drawn cycles",
                python::repr(id)
            )))
        })?;
    let prefix = set.prefix;
    let mut reasons = Vec::new();
    let named: Vec<&str> = read
        .iter()
        .copied()
        .filter(|line| {
            line.strip_prefix(prefix)
                .is_some_and(|rest| matches!(rest.chars().next(), None | Some(' ' | ':')))
        })
        .collect();
    let roots: Vec<Captures<'_>> = named
        .iter()
        .filter_map(|line| set.root.captures(line))
        .collect();
    let candidates = named
        .iter()
        .filter(|line| line[prefix.len()..].starts_with(':'))
        .count();
    // A root line holds a blank behind the prefix and a candidate a colon, so no line is both.
    let unread = named.len() - roots.len() - candidates;
    if unread > 0 {
        reasons.push(Text::from(format!(
            "{unread} {prefix} lines are neither root lines in the form nor its closing line"
        )));
    }
    let counts: Vec<(Vec<u32>, Vec<u32>)> = roots
        .iter()
        .map(|found| cycle_counts(&set.root, found))
        .collect();
    let kept = roots
        .iter()
        .zip(&counts)
        .filter(|(_, (of, held))| {
            u64::from(of[set.drawn]) > FLEET_CYCLE_ROUNDS || !(set.keeps)(of, held)
        })
        .map(|(found, _)| Text::from(&found[1]).repr())
        .collect::<Vec<_>>();
    if !kept.is_empty() {
        reasons.push(Text::from(format!(
            "roots {} do not hold their drawn faults",
            bracketed(kept)
        )));
    }
    closing_reasons(set, lines, candidates, &counts, &mut reasons);
    Ok(reasons)
}

/// `closing_reasons` appends the reasons of a set's closing line. A closing-line candidate starts
/// with the set's prefix and a colon; `candidates` counts them, and `counts` holds the counts of each
/// root line. The content checks apply to exactly one candidate that matches the set's closing form.
fn closing_reasons(
    set: &CycleSet,
    lines: &[Text],
    candidates: usize,
    counts: &[(Vec<u32>, Vec<u32>)],
    reasons: &mut Vec<Text>,
) {
    let prefix = set.prefix;
    let line = closing_line(lines, &format!("{prefix}:"), reasons);
    let totals = line.and_then(|line| set.closing.captures(scalar(line)));
    if candidates == 0 {
        reasons.push(Text::from(format!("no {prefix} closing line")));
    }
    let Some(totals) = totals else {
        if line.is_some() {
            reasons.push(Text::from(format!(
                "the {prefix} closing line is outside the form"
            )));
        }
        return;
    };
    let runs = digits(&totals[1]);
    let summed: Vec<u32> = totals
        .iter()
        .skip(2)
        .map(|group| {
            digits(
                group
                    .expect("every group of a closing line's form takes part in its match")
                    .as_str(),
            )
        })
        .collect();
    let expected: Vec<u128> = set
        .summed
        .iter()
        .map(|&at| counts.iter().map(|(of, _)| u128::from(of[at])).sum())
        .collect();
    let written = bracketed(summed.iter().map(u32::to_string));
    if runs as usize != counts.len()
        || !summed
            .iter()
            .map(|&total| u128::from(total))
            .eq(expected.iter().copied())
    {
        reasons.push(Text::from(format!(
            "the closing line names {runs} runs and totals {written}, the root lines {} and {}",
            counts.len(),
            bracketed(expected.iter().map(u128::to_string))
        )));
    }
    if set.nonzero.iter().any(|&at| summed[at] < 1) {
        reasons.push(Text::from(format!(
            "the closing line's totals {written} hold no drawn fault"
        )));
    }
}

/// `custom_harnesses` parses `crates/<krate>/Cargo.toml` under `top` as TOML and returns the
/// `name` of each `[[test]]` table whose `harness` member is the boolean `false`.
///
/// # Errors
///
/// `custom_harnesses` propagates errors from [`read_verbatim`]. A lone carriage return
/// produces a line-numbered [`Error::Refused`]; invalid TOML produces the parser's message,
/// and a table validation error produces the diagnostic from [`harnessed`]. Each diagnostic
/// carries the prefix `unreadable input <path>: `. It returns [`Error::Fault`] when the
/// parser's thread fails to start and when
/// `krate` contains a surrogate outside U+DC80 through U+DCFF, the surrogate range for undecodable
/// path bytes.
pub fn custom_harnesses(top: &Path, krate: &Text) -> Result<BTreeSet<Text>, Error> {
    let name = krate.to_os().ok_or_else(|| {
        Error::Fault(Text::from(format!(
            "the crate name {} is no path",
            krate.repr()
        )))
    })?;
    let path = top.join("crates").join(name).join("Cargo.toml");
    harnesses_at(&path)
}

/// For `path` equal to `top/crates/<name>/Cargo.toml`, `harnesses_at(path)` and [`custom_harnesses`]
/// return the same result.
pub fn harnesses_at(path: &Path) -> Result<BTreeSet<Text>, Error> {
    let manifest = read_verbatim(path)?;
    if let Some(line) = lone_return(&manifest) {
        return Err(refused(path, format!("line {line}: {LONE_RETURN}")));
    }
    let found = on_stack(|| harnessed(&manifest)).map_err(|error| {
        let words = format!(": the manifest's reader thread does not start: {error}");
        Error::Fault(text!("unreadable input ", path, words))
    })?;
    found.map_err(|words| refused(path, words))
}

/// `harnessed` returns the `name` of each `[[test]]` table of the TOML text `manifest` whose
/// `harness` member is the boolean `false`.
///
/// # Errors
///
/// `harnessed` returns the parser's message for invalid TOML. It reports violations of these
/// type requirements: `test` is an array of tables, a table's `name` is a string, and a
/// table's `harness` is a boolean.
fn harnessed(manifest: &str) -> Result<BTreeSet<Text>, String> {
    let document = DeTable::parse(manifest).map_err(|error| error.message().to_owned())?;
    let unread = || "test is no array of tables".to_owned();
    let tables = match document.get_ref().get("test").map(Spanned::get_ref) {
        None => return Ok(BTreeSet::new()),
        Some(DeValue::Array(tables)) => tables,
        Some(_) => return Err(unread()),
    };
    let mut found = BTreeSet::new();
    for table in tables {
        let DeValue::Table(table) = table.get_ref() else {
            return Err(unread());
        };
        let Some(DeValue::String(name)) = table.get("name").map(Spanned::get_ref) else {
            return Err("a [[test]] table holds no name that is a string".to_owned());
        };
        match table.get("harness").map(Spanned::get_ref) {
            None | Some(DeValue::Boolean(true)) => {}
            Some(DeValue::Boolean(false)) => {
                found.insert(Text::from(name.as_ref()));
            }
            Some(_) => {
                return Err(format!(
                    "the [[test]] table {name} holds a harness that is no boolean"
                ));
            }
        }
    }
    Ok(found)
}

/// Whether `target` is one of `custom`, the names [`custom_harnesses`] gives for its crate.
/// A target is matched by its executable key, its name with `_` for each `-`, as Cargo
/// names the test executable: the table `pro-be` answers for the target `pro_be`.
pub fn runs_custom_harness(custom: &BTreeSet<Text>, target: &Text) -> bool {
    let (hyphen, underscore) = (Text::from("-"), Text::from("_"));
    let key = |name: &Text| name.replace(&hyphen, &underscore);
    let wanted = key(target);
    custom.iter().any(|name| key(name) == wanted)
}

/// `libtest_lane` tells whether the target of the qualified lane `declared` runs libtest's harness.
/// With one test thread and capture disabled, libtest prints `test NAME ... ` before each case. The
/// function returns `false` for a `target` that [`runs_custom_harness`] finds among the
/// [`custom_harnesses`] of the lane's `crate`, by its executable key, and
/// `true` for every other string, number, boolean or null.
///
/// # Errors
///
/// `libtest_lane` propagates errors from [`custom_harnesses`]. It returns [`Error::Fault`] for a
/// non-object `declared`, a missing `target` or `crate`, a non-string `crate`, or an array or object
/// `target`.
pub fn libtest_lane(top: &Path, declared: &Value) -> Result<bool, Error> {
    let lane = lane_of(declared)?;
    let target = member(lane, "target", LANE)?;
    let krate = match member(lane, "crate", LANE)? {
        Value::String(name) => name,
        other => return Err(unreadable("`crate` of the lane", Some(other))),
    };
    let custom = custom_harnesses(top, krate)?;
    match target {
        Value::String(target) => Ok(!runs_custom_harness(&custom, target)),
        Value::Array(_) | Value::Object(_) => Err(unreadable("`target` of the lane", Some(target))),
        _ => Ok(true),
    }
}

const LANE: &str = "the lane";

fn lane_of(declared: &Value) -> Result<&Object, Error> {
    match declared {
        Value::Object(lane) => Ok(lane),
        other => Err(unreadable(LANE, Some(other))),
    }
}

/// A line of a case: its text, and for a line that starts as a digest row of the fleet's
/// scenarios once it is stripped ([`digest_row`]) the untrimmed text of it, from the row's first byte
/// in the text of the run to its line's end.
type Line<'a> = (&'a str, Option<&'a str>);

/// A case that printed its start line: its name, the lines printed since, and the count of those
/// lines that stood ahead of its latest lone outcome.
struct Started<'a> {
    name: &'a str,
    body: Vec<Line<'a>>,
    kept: Option<usize>,
}

/// The cases of a run in the order of their first record, each with its output lines.
#[derive(Default)]
struct Outputs<'a> {
    cases: Vec<(Text, Vec<Text>)>,
    /// The digest rows of each case of `cases`, in the cases' order: each with its place among the
    /// case's lines, in rising order, and untrimmed.
    rows: Vec<Vec<Untrimmed>>,
    /// `index` maps each case's name to its position in `cases`.
    index: HashMap<&'a str, usize>,
}

impl<'a> Outputs<'a> {
    /// `take` adds `taken` to the lines of the case `name`, which it records at the end of `cases`
    /// on the name's first use.
    fn take(&mut self, name: &'a str, taken: &[Line<'a>]) {
        let at = *self.index.entry(name).or_insert_with(|| {
            self.cases.push((Text::from(name), Vec::new()));
            self.rows.push(Vec::new());
            self.cases.len() - 1
        });
        let lines = &mut self.cases[at].1;
        for (line, untrimmed) in taken {
            if let Some(row) = untrimmed {
                self.rows[at].push((lines.len(), Text::from(*row)));
            }
            lines.push(Text::from(*line));
        }
    }

    /// `commit` gives a started case the lines ahead of its latest lone outcome. A case without such
    /// an outcome stays unrecorded.
    fn commit(&mut self, started: Option<Started<'a>>) {
        if let Some(Started {
            name,
            body,
            kept: Some(kept),
        }) = started
        {
            self.take(name, &body[..kept]);
        }
    }
}

/// `test_outputs` returns the cases of the run `text` that it records, in the order of their first
/// record, with their output lines, each stripped; the text behind a start line stands as the
/// stripped start line holds it behind `... `. A line ends at a line
/// feed, at a carriage return and at the other breaks of [`Text::splitlines`], and a carriage return
/// with a line feed behind it ends one line, so a run with either line ending gives the same lines.
/// The first rule that holds decides a stripped line. A header, a
/// `test result:` line and a `running N tests` banner commit the started case and drop the waiting
/// lines. An outcome on a case's own line commits the started case, records its case with the waiting
/// lines when `preceding` and with none otherwise, and drops the waiting lines. A lone outcome behind
/// a start marks the lines the started case keeps. A start commits the started case, drops the
/// waiting lines and starts its case with the text behind `... `. Any other line joins the started
/// case's lines, or the waiting lines when no case is started. The end of the text commits the started
/// case. Committing records a case that holds a lone outcome with the lines ahead of its latest one.
///
/// # Errors
///
/// [`Error::Fault`] names the first line that holds a lone surrogate, by its number from 1.
pub fn test_outputs(text: &Text, preceding: bool) -> Result<Vec<(Text, Vec<Text>)>, Error> {
    Ok(outputs_of(text, preceding)?.cases)
}

/// `behind` gives `line`, a line of the run's text, from the byte `at` of its stripped form to the
/// line's end, with the blanks that stand behind the stripped form.
fn behind(line: &str, at: usize) -> &str {
    &line.trim_start_matches(|c: char| is_space(u32::from(c)))[at..]
}

/// `row_text` gives `raw`, a line of the run's text untrimmed, where the line starts as a digest row
/// of the fleet's scenarios once it is stripped.
fn row_text(raw: &str) -> Option<&str> {
    Some(raw).filter(|raw| digest_row(strip_str(raw)))
}

/// `outputs_of` reads the run `text` as [`test_outputs`] states and gives, beside each case's
/// lines, the case's digest rows untrimmed. A line that starts as a digest row of the
/// fleet's scenarios once it is stripped ([`digest_row`]) stands among the case's `rows` with its
/// place among the case's lines and with the text of it untrimmed, from the row's own first byte: the
/// whole line, with the blanks ahead of it and behind it, where the row has a line of its own, and
/// the text behind the `... ` of a start line up to that line's end, with the blanks ahead of the
/// row and behind it, where a case prints the row on its start line. The lines are those of `text`:
/// a line ends at each break of [`Text::splitlines`], and the selector's command and the
/// receipts' verifier read `text` through the selector's reader, which takes a terminal's colour
/// sequences out.
fn outputs_of(text: &Text, preceding: bool) -> Result<Outputs<'_>, Error> {
    let mut outputs = Outputs::default();
    let mut pending: Vec<Line<'_>> = Vec::new();
    let mut started: Option<Started<'_>> = None;
    for (at, range) in text.line_ranges().enumerate() {
        let Ok(line) = std::str::from_utf8(&text.as_bytes()[range]) else {
            return Err(Error::Fault(Text::from(format!(
                "the judge cannot read line {} of the run: it holds a lone surrogate",
                at + 1
            ))));
        };
        let stripped = strip_str(line);
        if target_of(stripped).is_some()
            || stripped.starts_with("test result:")
            || BANNER.is_match(stripped)
        {
            outputs.commit(started.take());
            pending.clear();
        } else if let Some(outcome) = OUTCOME.captures(stripped) {
            outputs.commit(started.take());
            let name = outcome
                .get(1)
                .expect("an outcome line names its case")
                .as_str();
            let taken: &[Line<'_>] = if preceding { &pending } else { &[] };
            outputs.take(name, taken);
            pending.clear();
        } else if let Some(case) = started.as_mut().filter(|_| FINISHED.is_match(stripped)) {
            case.kept = Some(case.body.len());
        } else if let Some(begun) = STARTED.captures(stripped) {
            outputs.commit(started.take());
            pending.clear();
            started = Some(Started {
                name: begun.get(1).expect("a start line names its case").as_str(),
                body: begun
                    .get(3)
                    .filter(|rest| !rest.is_empty())
                    .map(|rest| (rest.as_str(), row_text(behind(line, rest.start()))))
                    .into_iter()
                    .collect(),
                kept: None,
            });
        } else if let Some(case) = started.as_mut() {
            case.body.push((stripped, row_text(line)));
        } else {
            pending.push((stripped, row_text(line)));
        }
    }
    outputs.commit(started.take());
    Ok(outputs)
}

/// `judge_rows` returns the verdict of each row of the qualified lane `declared`, in the rows' order:
/// an object of the row's `id` and `kind`, `credited`, which is true for a row without reasons, and
/// `reasons`. `text` is the lane's run output and `summaries` its parsed summaries, whose `ok` names
/// over all targets count how often each test passed. `judge_rows` reads each case's lines as
/// [`test_outputs`] gives them, with `preceding` set for a lane whose target runs a custom harness
/// and cleared for a lane whose target runs libtest. The `bound`, the witnesses, the `member` pattern
/// and the patterns of `printed` search those lines. The judge of the `fleet-scenarios` row
/// reads them too, and takes beside them the digest rows untrimmed, as `text` holds them; the
/// documentation of `digest_reasons` in that judge's module states when and how it compares that
/// text.
///
/// # Errors
///
/// `judge_rows` propagates the errors of [`libtest_lane`], [`test_outputs`], [`members_of`] and the
/// row's fleet judge. It returns [`Error::Fault`] for a `rows`, `tests` or `witnesses` that is a
/// number, a boolean or null; a row that is no object or lacks `tests`, `id` or `kind`; an array or
/// object among the `tests` or as the `id`; and, for a row with a line, a `bound`, witness or `member`
/// that is no string of scalar values, that [`Pattern::compile`] refuses or whose search exceeds the
/// step limit, a missing `member` beside `members`, a `member` without a capturing group, member
/// names that mix a match with group 1 unset and a named one in one reason, a `printed` that is no
/// object, a test's patterns in it that are no list, and such a pattern that fails as a witness does.
pub fn judge_rows(
    top: &Path,
    declared: &Value,
    text: &Text,
    summaries: &[(String, Summary)],
) -> Result<Vec<Value>, Error> {
    let outputs = outputs_of(text, !libtest_lane(top, declared)?)?;
    let outputs: HashMap<&Text, Output<'_>> = outputs
        .cases
        .iter()
        .zip(&outputs.rows)
        .map(|((name, lines), rows)| (name, (lines.as_slice(), rows.as_slice())))
        .collect();
    let mut passed: HashMap<&str, usize> = HashMap::new();
    for name in summaries.iter().flat_map(|(_, summary)| summary.ok()) {
        *passed.entry(name).or_default() += 1;
    }
    let rows = member(lane_of(declared)?, "rows", LANE)?;
    let rows =
        python::iterated(rows).ok_or_else(|| unreadable("`rows` of the lane", Some(rows)))?;
    rows.iter()
        .map(|row| verdict(row, &outputs, &passed))
        .collect()
}

const ROW: &str = "the row";

/// A case's lines and its digest rows untrimmed, as [`outputs_of`] gives them.
type Output<'a> = (&'a [Text], &'a [Untrimmed]);

fn verdict(
    row: &Value,
    outputs: &HashMap<&Text, Output<'_>>,
    passed: &HashMap<&str, usize>,
) -> Result<Value, Error> {
    let tests = member_of(row, "tests")?;
    let tests =
        python::iterated(tests).ok_or_else(|| unreadable("`tests` of the row", Some(tests)))?;
    let Value::Object(object) = row else {
        unreachable!("`member_of` read a member of the row");
    };
    let mut lines: Vec<&Text> = Vec::new();
    let mut printed: Vec<Printed<'_>> = Vec::new();
    let mut rows: Vec<&[Untrimmed]> = Vec::new();
    for test in tests.iter() {
        match test {
            Value::String(name) => {
                let (own, digests) = outputs.get(name).copied().unwrap_or_default();
                lines.extend(own);
                printed.push((name, own));
                rows.push(digests);
            }
            Value::Array(_) | Value::Object(_) => {
                return Err(unreadable("a test of the row", Some(test)));
            }
            _ => {}
        }
    }
    let passes = |test: &Value| match test {
        Value::String(name) => name
            .to_str()
            .and_then(|name| passed.get(name))
            .copied()
            .unwrap_or(0),
        _ => 0,
    };
    let mut reasons = Vec::new();
    for (words, listed) in [
        (
            "did not pass",
            passes_where(&tests, |count| count == 0, passes),
        ),
        (
            "ran more than once",
            passes_where(&tests, |count| count > 1, passes),
        ),
    ] {
        if !listed.is_empty() {
            reasons.push(Text::from(format!("tests {} {words}", bracketed(listed))));
        }
    }
    let witnesses = match object.get("witnesses") {
        None => Cow::Borrowed(&[][..]),
        Some(listed) => python::iterated(listed)
            .ok_or_else(|| unreadable("`witnesses` of the row", Some(listed)))?,
    };
    let bound = object.get("bound").map(|pattern| (pattern, true));
    // Whether a line of `lines` is taken by the bound, by a witness or by the member expression.
    let mut taken = vec![false; lines.len()];
    for (pattern, bounds) in bound
        .into_iter()
        .chain(witnesses.iter().map(|witness| (witness, false)))
    {
        let found = searched(pattern, &lines, &mut taken)?.len();
        let pattern = python::repr(pattern);
        match (found, bounds) {
            (1, _) => {}
            (_, true) => reasons.push(Text::from(format!(
                "bound incomplete: {found} lines match {pattern}"
            ))),
            (0, false) => reasons.push(Text::from(format!("missing witness {pattern}"))),
            (_, false) => reasons.push(Text::from(format!("repeated witness {pattern}"))),
        }
    }
    if object.get("members").is_some() {
        member_reasons(row, object, &lines, &mut taken, &mut reasons)?;
    }
    if let Some(declared) = object.get("printed") {
        printer_reasons(declared, &printed, &taken, &mut reasons)?;
    }
    let id = member(object, "id", ROW)?;
    match id {
        Value::String(name) => {
            if let Some(judged) = name
                .to_str()
                .and_then(|name| fleet_reasons(name, row, &lines, &printed, &rows))
            {
                reasons.extend(judged?);
            }
        }
        Value::Array(_) | Value::Object(_) => {
            return Err(unreadable("`id` of the row", Some(id)));
        }
        _ => {}
    }
    let mut verdict = Object::new();
    verdict.insert("id", id.clone());
    verdict.insert("kind", member(object, "kind", ROW)?.clone());
    verdict.insert("credited", Value::Bool(reasons.is_empty()));
    verdict.insert(
        "reasons",
        Value::Array(reasons.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(verdict))
}

fn passes_where(
    tests: &[Value],
    holds: impl Fn(usize) -> bool,
    passes: impl Fn(&Value) -> usize,
) -> Vec<String> {
    tests
        .iter()
        .filter(|test| holds(passes(test)))
        .map(python::repr)
        .collect()
}

/// `search_fault` is the fault of a `pattern` the judge cannot search with, for `reason`.
fn search_fault(pattern: &Value, reason: &dyn std::fmt::Display) -> Error {
    Error::Fault(Text::from(format!(
        "the judge cannot search with the pattern {}: {reason}",
        python::repr(pattern)
    )))
}

/// `compiled_of` reads `pattern`, a string of scalar values, and compiles it.
fn compiled_of(pattern: &Value) -> Result<Pattern, Error> {
    let text = match pattern {
        Value::String(text) => text
            .to_str()
            .ok_or_else(|| search_fault(pattern, &"it holds a lone surrogate"))?,
        other => {
            let kind = python::type_name(other);
            return Err(search_fault(pattern, &format_args!("it is of type {kind}")));
        }
    };
    Pattern::compile(text).map_err(|refusal| search_fault(pattern, &refusal))
}

/// `searched` returns the match of `pattern` on each of `lines` that holds one, in the lines' order,
/// and marks in `taken` the place of each such line. It reads and compiles `pattern` once `lines`
/// holds a line, so with no line every `pattern` gives an empty list.
fn searched(pattern: &Value, lines: &[&Text], taken: &mut [bool]) -> Result<Vec<Match>, Error> {
    if lines.is_empty() {
        return Ok(Vec::new());
    }
    let compiled = compiled_of(pattern)?;
    let mut found = Vec::new();
    for (line, taken) in lines.iter().zip(taken) {
        let line = line
            .to_str()
            .expect("a line of `test_outputs` holds scalar values");
        let matched = compiled.search(line);
        let matched = matched.map_err(|exceeded| search_fault(pattern, &exceeded))?;
        *taken |= matched.is_some();
        found.extend(matched);
    }
    Ok(found)
}

/// `printing` gives the places in `owners` of the tests that print `line`: `owners` holds, for each
/// test of a row's `printed` in the member's order, the test's compiled patterns, and a test prints
/// the line where one of its patterns matches it. [`printer_reasons`] and the check of a row's stored
/// sample lines both decide by this function.
///
/// # Errors
///
/// The place of the owner and of its pattern whose search exceeds the step limit, with the matcher's
/// fault. Such a search gives no answer, and no caller takes it for a pattern that does not match.
pub(super) fn printing(
    owners: &[&[Pattern]],
    line: &str,
) -> Result<Vec<usize>, (usize, usize, StepsExceeded)> {
    let mut printing = Vec::new();
    for (owner, patterns) in owners.iter().enumerate() {
        for (place, pattern) in patterns.iter().enumerate() {
            let matched = pattern.search(line);
            if matched
                .map_err(|exceeded| (owner, place, exceeded))?
                .is_some()
            {
                printing.push(owner);
                break;
            }
        }
    }
    Ok(printing)
}

/// `printer_reasons` adds the reasons that a line of the row lacks the one test that prints it, by
/// `declared`, the row's `printed` member: an object from a test to the list of the patterns of the
/// lines that test prints. The rules that every row holds search the joined lines of the row's tests,
/// so without these reasons a line moved between two of them, with both passing, changes no verdict.
/// For each test of `printed` in its order the function adds, in this order:
///
/// - for each other test that `declared` names, in the member's order, the count of the test's lines
///   that a pattern of the other matches and no pattern of its own does, whether a rule of the row
///   takes the line or not;
/// - the count of the test's lines that `taken` marks, the lines that the row's bound, a witness or
///   its member expression takes, and that the patterns of no test of `declared` match;
/// - the count of such lines that the patterns of more than one test of `declared` match, the
///   printing test among them or not.
///
/// A line that `taken` marks so counts for its row only where exactly one test of `declared` prints
/// it ([`printing`]) and that test is the one whose output holds it. A line that no rule of the row
/// takes and that a pattern of its own test matches is searched with no other test's patterns. The
/// function reads `declared` once a test of the row holds a line.
///
/// # Errors
///
/// [`Error::Fault`] for a `declared` that is no object, for a test's patterns that are no list, and
/// for a pattern that is no string of scalar values, that [`Pattern::compile`] refuses or whose
/// search exceeds the step limit.
fn printer_reasons(
    declared: &Value,
    printed: &[Printed<'_>],
    taken: &[bool],
    reasons: &mut Vec<Text>,
) -> Result<(), Error> {
    if printed.iter().all(|(_, lines)| lines.is_empty()) {
        return Ok(());
    }
    let Value::Object(declared) = declared else {
        return Err(unreadable("`printed` of the row", Some(declared)));
    };
    let mut owners: Vec<&Text> = Vec::new();
    let mut written: Vec<&[Value]> = Vec::new();
    let mut compiled: Vec<Vec<Pattern>> = Vec::new();
    for (test, patterns) in declared.iter() {
        let Value::Array(patterns) = patterns else {
            let what = "the patterns of a test in `printed` of the row";
            return Err(unreadable(what, Some(patterns)));
        };
        let read = patterns.iter().map(compiled_of);
        owners.push(test);
        written.push(patterns);
        compiled.push(read.collect::<Result<_, Error>>()?);
    }
    // The tests of `among`, places in `owners`, that print `line`.
    let prints = |among: &[usize], line: &Text| -> Result<Vec<usize>, Error> {
        let line = line
            .to_str()
            .expect("a line of `test_outputs` holds scalar values");
        let patterns: Vec<&[Pattern]> = among.iter().map(|at| compiled[*at].as_slice()).collect();
        match printing(&patterns, line) {
            Ok(found) => Ok(found.into_iter().map(|at| among[at]).collect()),
            Err((owner, place, exceeded)) => {
                Err(search_fault(&written[among[owner]][place], &exceeded))
            }
        }
    };
    let every: Vec<usize> = (0..owners.len()).collect();
    let mut judged: Vec<&Text> = Vec::new();
    let mut from = 0;
    for (test, lines) in printed {
        let taken = &taken[from..from + lines.len()];
        from += lines.len();
        if judged.contains(test) {
            continue;
        }
        judged.push(test);
        let own: Vec<usize> = every
            .iter()
            .copied()
            .filter(|at| owners[*at] == *test)
            .take(1)
            .collect();
        let others: Vec<usize> = every
            .iter()
            .copied()
            .filter(|at| owners[*at] != *test)
            .collect();
        let mut counts = vec![0usize; owners.len()];
        let (mut unprinted, mut shared) = (0usize, 0usize);
        for (line, taken) in lines.iter().zip(taken) {
            let by_own = !prints(&own, line)?.is_empty();
            if by_own && !taken {
                continue;
            }
            let by_others = prints(&others, line)?;
            if !by_own {
                for owner in &by_others {
                    counts[*owner] += 1;
                }
            }
            if *taken {
                match usize::from(by_own) + by_others.len() {
                    0 => unprinted += 1,
                    1 => {}
                    _ => shared += 1,
                }
            }
        }
        for (count, owner) in counts.into_iter().zip(&owners) {
            if count > 0 {
                let count = count.to_string();
                reasons.push(text!(
                    *test,
                    " prints ",
                    count,
                    " lines that ",
                    *owner,
                    " prints"
                ));
            }
        }
        for (count, printers) in [(unprinted, "no test"), (shared, "more than one test")] {
            if count > 0 {
                let words = format!(
                    " prints {count} lines that the row's bound, witnesses or member take and {printers} of `printed` prints"
                );
                reasons.push(text!(*test, words));
            }
        }
    }
    Ok(())
}

/// `member_reasons` adds the reasons the names that group 1 of the row's `member` captures on `lines`
/// disagree with [`members_of`] the row: the members no line names, the names outside the members,
/// and the names on more than one line, each list sorted. A match that leaves group 1 unset counts
/// under the name `None`. It marks in `taken` the place of each line that the `member` matches.
fn member_reasons(
    row: &Value,
    object: &Object,
    lines: &[&Text],
    taken: &mut [bool],
    reasons: &mut Vec<Text>,
) -> Result<(), Error> {
    let mut named: BTreeMap<Option<Text>, usize> = BTreeMap::new();
    if !lines.is_empty() {
        let pattern = member(object, "member", ROW)?;
        for found in searched(pattern, lines, taken)? {
            let name = match found.group() {
                Group::Absent => {
                    return Err(Error::Fault(Text::from(format!(
                        "the judge cannot read a member with the pattern {}: it holds no capturing group",
                        python::repr(pattern)
                    ))));
                }
                Group::Unset => None,
                Group::Set { text, .. } => Some(Text::from(text.as_str())),
            };
            *named.entry(name).or_default() += 1;
        }
    }
    let members: BTreeSet<Text> = members_of(row)?.into_iter().collect();
    let skipped = members
        .iter()
        .filter(|name| !named.contains_key(&Some((*name).clone())))
        .map(Some)
        .collect::<Vec<_>>();
    let outside = |name: &Option<Text>| name.as_ref().is_none_or(|name| !members.contains(name));
    let unexpected = named.keys().filter(|name| outside(name));
    let repeated = named
        .iter()
        .filter(|(_, count)| **count > 1)
        .map(|(name, _)| name);
    for (verb, names) in [
        ("skipped", skipped),
        ("unexpected", unexpected.map(Option::as_ref).collect()),
        ("repeated", repeated.map(Option::as_ref).collect()),
    ] {
        if names.is_empty() {
            continue;
        }
        // Group 1 unset orders against no name, so it stands in a reason alone.
        if names.len() > 1 && names.contains(&None) {
            return Err(Error::Fault(Text::from(format!(
                "the judge cannot sort the {verb} members: a match that names none stands beside names"
            ))));
        }
        let names = names
            .into_iter()
            .map(|name| name.map_or_else(|| "None".to_owned(), Text::repr));
        reasons.push(Text::from(format!("{verb} members {}", bracketed(names))));
    }
    Ok(())
}

/// `fleet_reasons` returns the reasons of the fleet judge of the row `id`, or `None` for an id
/// outside [`FLEET_JUDGES`]. `lines` are the joined lines of the row's tests and `printed` each of
/// those tests with its own lines: the judge of the `fleet-scenarios` row reads `printed`, since that
/// row names two tests that print lines of different kinds, and every other judge reads `lines`.
/// `rows` holds, for each test of `printed` in order, its digest rows untrimmed, which the judge of
/// the `fleet-scenarios` row alone reads.
fn fleet_reasons(
    id: &str,
    row: &Value,
    lines: &[&Text],
    printed: &[Printed<'_>],
    rows: &[&[Untrimmed]],
) -> Option<Result<Vec<Text>, Error>> {
    if !FLEET_JUDGES.contains(&id) {
        return None;
    }
    if id == "fleet-scenarios" {
        return Some(judge_run(row, printed, rows));
    }
    let lines: Vec<Text> = lines.iter().map(|line| (*line).clone()).collect();
    Some(match id {
        "fleet-cycles" => judge_fleet_cycles(&lines),
        _ => judge_fleet_cycle_set(row, &lines),
    })
}

#[cfg(test)]
#[path = "rows_tests.rs"]
mod tests;
