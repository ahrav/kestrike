//! What the game-day judge's eleven rules read from one loaded evidence directory: the evidence cut at the
//! end of observation, the budgets, facts about the stop, each shard and each witness key, and the reach.
//! [`reading`] returns these rule inputs or the judge's first refusal.
//!
//! The module compares timestamps as exact decimals. [`later`] compares timestamps from different writers
//! using the package's clock error. The rules read the evidence cut at the end of observation
//! ([`Observed`]); [`reach`] reads the evidence as loaded, so a version the cut drops still counts toward
//! the reach.

use std::collections::{BTreeMap, BTreeSet};

use super::evidence::{Evidence, layout_of};
use super::exact::shown;
use super::order::{ends_observation, later, time};
use super::package::{number, shards};
use super::reach::roles_reach;
use super::refusal::{Refusal, need, said};
use super::schema::{
    Names, Scalar, checked_field, checked_list, checked_member, checked_object, checked_text,
    sorted,
};
use crate::decimal::Decimal;
use crate::json::{Object, Value};
use crate::python::{repr, str_of};
use crate::text::Text;

/// The budgets that bound GD-2's hypothesis clauses, in the clauses' order.
pub const BUDGETS: [&str; 2] = ["re-enrollment-drain", "origin-load"];

/// [`observed`] cuts the loaded evidence at the end of observation. Every host row of
/// `activations.jsonl` stays and holds the activations stamped strictly before that cut; each other
/// `.jsonl` file retains the rows stamped strictly before the cutoff.
#[derive(Debug)]
pub struct Observed<'a> {
    evidence: &'a Evidence,
    files: BTreeMap<Text, Value>,
    end: Decimal,
    restored: bool,
    cut: bool,
    short: Object,
}

impl<'a> Observed<'a> {
    pub(super) fn evidence(&self) -> &'a Evidence {
        self.evidence
    }

    pub fn package(&self) -> &'a Object {
        self.evidence.package()
    }

    /// The cut rows of a `.jsonl` file, the loaded value of another file, or `None` for an absent file.
    pub fn file(&self, rel: &str) -> Option<&Value> {
        if rel.ends_with(".jsonl") {
            self.files.get(&Text::from(rel))
        } else {
            self.evidence.file(rel)
        }
    }

    pub fn end(&self) -> &Decimal {
        &self.end
    }

    /// `restored` tells the rules whether observation ends before the run window's end.
    pub fn restored(&self) -> bool {
        self.restored
    }

    /// Whether the restoration mark ends observation.
    pub fn cut(&self) -> bool {
        self.cut
    }

    /// Entries contain the `to` values of all `coverage.json` spans that end before the cutoff used by
    /// [`observed`].
    pub fn short(&self) -> &Object {
        &self.short
    }

    /// `ending_at` returns a restored copy whose observation ends at `end`. The copy retains every row in
    /// `self`, including any stamped at or after `end`, and keeps the [`cut`](Self::cut) mark and the
    /// [`short`](Self::short) spans of `self`.
    pub(super) fn ending_at(&self, end: Decimal) -> Self {
        Self {
            evidence: self.evidence,
            files: self.files.clone(),
            end,
            restored: true,
            cut: self.cut,
            short: self.short.clone(),
        }
    }
}

/// `observed` cuts `evidence` at the end of observation: the run window's end, or, where the restoration
/// mark ends observation ([`ends_observation`]), that mark's time less `clock_error_seconds`. Every row of
/// `activations.jsonl` stays, holding its activations below the end, so a row may hold an empty list.
///
/// # Panics
///
/// When `evidence` holds a package or a file off the layout, which [`load_evidence`] refuses.
///
/// [`load_evidence`]: super::load_evidence
pub fn observed(evidence: &Evidence) -> Observed<'_> {
    let p = evidence.package();
    let error = number(checked_member(p, "clock_error_seconds"));
    let mark = evidence
        .file("injection/restoration.json")
        .map(|mark| checked_field(mark, "time"));
    let back = mark.filter(|_| ends_observation(p, mark));
    let end = match back {
        Some(back) => &number(back) - &error,
        None => number(checked_field(checked_member(p, "run"), "end")),
    };
    let below = |row: &Value| time(row) < end;
    let mut files = BTreeMap::new();
    for (rel, _, _) in layout_of(p) {
        let name = rel
            .to_str()
            .expect("a file of the layout has an ASCII name");
        let Some(rows) = evidence.file(name).filter(|_| name.ends_with(".jsonl")) else {
            continue;
        };
        let rows = checked_list(rows).iter();
        let kept = if name == "activations.jsonl" {
            rows.map(|row| {
                let mut kept = Object::new();
                for (key, member) in checked_object(row).iter() {
                    let member = if *key == "activations" {
                        let made = checked_list(member).iter().filter(|a| below(a));
                        Value::Array(made.cloned().collect())
                    } else {
                        member.clone()
                    };
                    kept.insert(key.clone(), member);
                }
                Value::Object(kept)
            })
            .collect()
        } else {
            rows.filter(|row| below(row)).cloned().collect()
        };
        files.insert(rel, Value::Array(kept));
    }
    let coverage = evidence
        .file("coverage.json")
        .expect("the layout requires the coverage");
    let mut short = Object::new();
    for (rel, span) in checked_object(coverage).iter() {
        let to = checked_field(span, "to");
        if number(to) < end {
            short.insert(rel.clone(), to.clone());
        }
    }
    Observed {
        evidence,
        files,
        end,
        restored: back.is_some(),
        cut: back.is_some(),
        short,
    }
}

fn members(value: &Value) -> BTreeMap<&Text, &Value> {
    checked_object(value)
        .iter()
        .map(|(key, item)| (key, item))
        .collect()
}

/// # Panics
///
/// `inside` panics if `t` or a `span` bound it evaluates fails the finite JSON number check.
pub fn inside(t: &Value, span: &Value) -> bool {
    let t = number(t);
    number(checked_field(span, "start")) <= t && t < number(checked_field(span, "end"))
}

/// `in_run` applies only the package's run window: rows a rule takes from [`Observed::file`] are already
/// cut by [`observed`] at the end of observation.
///
/// # Panics
///
/// When a row lacks a finite numeric top-level `time`, as a host row of `activations.jsonl` does.
pub fn in_run<'v>(observed: &Observed<'_>, rows: &'v [Value]) -> Vec<&'v Value> {
    let run = checked_member(observed.package(), "run");
    let (start, end) = (
        number(checked_field(run, "start")),
        number(checked_field(run, "end")),
    );
    rows.iter()
        .filter(|row| {
            let t = time(row);
            start <= t && t < end
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq)]
pub struct Budget {
    value: Option<Value>,
    source: Option<&'static str>,
}

impl Budget {
    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }

    /// `source` returns `Some("catalog")` or `Some("package")` to identify the value's origin, and `None`
    /// when `value` is `None`.
    pub fn source(&self) -> Option<&'static str> {
        self.source
    }
}

/// `bounds` returns budgets in [`BUDGETS`] order. A positive catalog `value` takes precedence; a null
/// `value` selects the package's working value, or no value where the package names none.
/// `budgets` is the catalog's `budgets` object.
///
/// # Errors
///
/// Each [`BUDGETS`] entry of `budgets` must be an object whose `value` is null or positive; `bounds`
/// refuses the first budget that breaks this.
///
/// # Panics
///
/// `bounds` panics if `p["working_budgets"]` fails the required-object check, which [`load_evidence`]
/// enforces.
///
/// [`load_evidence`]: super::load_evidence
pub fn bounds(
    budgets: &Object,
    evidence: &Evidence,
) -> Result<Vec<(&'static str, Budget)>, Refusal> {
    let working = checked_member(evidence.package(), "working_budgets");
    let working = checked_object(working);
    let mut used = Vec::new();
    for budget in BUDGETS {
        let value = match budgets.get(budget) {
            Some(Value::Object(entry)) => entry.get("value"),
            _ => None,
        };
        let value = value
            .filter(|value| **value == Value::Null || Scalar::Positive.holds(value, &Names::new()));
        let value = value.ok_or_else(|| {
            Refusal::new(said!(
                "the catalog holds no budget ",
                budget,
                " with a null or positive value"
            ))
        })?;
        let (value, source) = match (value, working.get(budget)) {
            (Value::Null, Some(working)) if *working != Value::Null => {
                (Some(working.clone()), Some("package"))
            }
            (Value::Null, _) => (None, None),
            (value, _) => (Some(value.clone()), Some("catalog")),
        };
        used.push((budget, Budget { value, source }));
    }
    Ok(used)
}

#[derive(Clone, Debug, PartialEq)]
pub struct History {
    refs: Vec<Value>,
    after: Vec<Value>,
}

impl History {
    pub fn refs(&self) -> &[Value] {
        &self.refs
    }

    pub fn after(&self) -> &[Value] {
        &self.after
    }
}

/// The stop time comes from `injection/stopped.json` where that report names the target's instance in
/// state `stopped`.
#[derive(Clone, Debug)]
pub struct Facts {
    target: Text,
    owned: Vec<Text>,
    stood: Vec<Text>,
    stop: Option<Value>,
    mark: Value,
    error: Decimal,
    requested: BTreeSet<Text>,
    first_hit: Object,
    undecided: BTreeSet<Text>,
    budgets: Vec<(&'static str, Budget)>,
    never: Vec<Text>,
    write: Vec<(Text, Vec<Value>)>,
    history: Vec<(Text, History)>,
    unplaced: BTreeSet<Text>,
}

impl Facts {
    pub fn target(&self) -> &Text {
        &self.target
    }

    pub fn owned(&self) -> &[Text] {
        &self.owned
    }

    pub fn stood(&self) -> &[Text] {
        &self.stood
    }

    pub fn stop(&self) -> Option<&Value> {
        self.stop.as_ref()
    }

    pub fn error(&self) -> &Decimal {
        &self.error
    }

    pub fn requested(&self) -> &BTreeSet<Text> {
        &self.requested
    }

    pub fn first_hit(&self) -> &Object {
        &self.first_hit
    }

    pub fn undecided(&self) -> &BTreeSet<Text> {
        &self.undecided
    }

    pub fn budgets(&self) -> &[(&'static str, Budget)] {
        &self.budgets
    }

    /// # Panics
    ///
    /// `bound` panics if `self.budgets` has no entry named `name`.
    pub fn bound(&self, name: &str) -> Option<&Value> {
        let found = self.budgets.iter().find(|(budget, _)| *budget == name);
        let (_, budget) = found.unwrap_or_else(|| panic!("{name} is a budget of BUDGETS"));
        budget.value()
    }

    pub fn never(&self) -> &[Text] {
        &self.never
    }

    pub fn writes(&self) -> &[(Text, Vec<Value>)] {
        &self.write
    }

    /// `write` returns `Some(rows)` exactly when the target owned `shard`.
    pub fn write(&self, shard: &Text) -> Option<&[Value]> {
        let found = self.write.iter().find(|(owned, _)| owned == shard);
        found.map(|(_, rows)| rows.as_slice())
    }

    pub fn history(&self) -> &[(Text, History)] {
        &self.history
    }

    pub fn history_of(&self, shard: &Text) -> Option<&History> {
        let found = self.history.iter().find(|(name, _)| name == shard);
        found.map(|(_, history)| history)
    }

    /// `mark` is the stamp of the reference the version rules read from: the stop where the roles read
    /// is at or after it, and the roles read otherwise.
    pub fn mark(&self) -> &Value {
        &self.mark
    }

    /// `after_ref` tells whether stamp `t` is at or after [`mark`](Self::mark), as [`later`] compares.
    ///
    /// # Panics
    ///
    /// `after_ref` panics where [`later`] panics on `t`.
    pub fn after_ref(&self, t: &Value) -> Option<bool> {
        later(t, &self.mark, &self.error)
    }

    /// The shards whose file can lack a place of the stop: behind a roles read at or after the stop, a
    /// shard whose reference [`unread_reference`](Self::unread_reference) leaves undecided, or one
    /// whose file contains no version named by the read and either satisfies [`unnamed`] or starts
    /// after the clock error before the stop.
    pub fn unplaced(&self) -> &BTreeSet<Text> {
        &self.unplaced
    }

    /// `unread_reference` returns the reason the records for `shard` in `seen` leave the shard's
    /// reference undecided, or `None`. It answers, in this order: the file can lack the
    /// version the roles read names ([`unnamed`]); behind a roles read at or after the stop that names
    /// a version of the file, the file holds no version at or after its span's start that is surely
    /// before the stop; the version the read names stands behind a cut version that is not surely
    /// before the read, or behind the cut's end,
    /// and the last version surely before the read is absent or stamped before the span's start.
    pub(super) fn unread_reference(&self, seen: &Observed<'_>, shard: &Text) -> Option<Text> {
        unread_reference(seen, self.stop.as_ref(), &self.error, shard)
    }
}

fn reference_stop<'v>(read: &Value, stop: Option<&'v Value>) -> Option<&'v Value> {
    stop.filter(|stop| number(read) >= number(stop))
}

fn anchor(observed: &Observed<'_>, shard: &Text) -> Option<usize> {
    observed.evidence.anchors().get(shard).copied().flatten()
}

/// `covered` returns `(from, to)` for the coverage span of `shard`'s records file.
pub(super) fn covered(observed: &Observed<'_>, shard: &Text) -> (Decimal, Decimal) {
    let coverage = observed
        .evidence
        .file("coverage.json")
        .expect("the layout requires the coverage");
    let span = checked_object(coverage)
        .get_text(&said!("records/", shard, ".jsonl"))
        .expect("the layout covers each shard's records");
    (
        number(checked_field(span, "from")),
        number(checked_field(span, "to")),
    )
}

/// `unnamed` tells whether the roles read names a version that the rows read of `shard`'s file can
/// lack. The read names such a version where the shard has no anchor and the latest stamp of the named
/// version, the read's stamp plus `error`, lies past the collection's `to` or at or after the end of
/// observation.
fn unnamed(observed: &Observed<'_>, error: &Decimal, shard: &Text) -> bool {
    let past = &time(roles(observed.evidence)) + error;
    let (_, to) = covered(observed, shard);
    anchor(observed, shard).is_none() && (to < past || observed.end <= past)
}

fn unread_reference(
    observed: &Observed<'_>,
    stop: Option<&Value>,
    error: &Decimal,
    shard: &Text,
) -> Option<Text> {
    let read = checked_field(roles(observed.evidence), "time");
    let rows = records(observed, shard);
    let (from, _) = covered(observed, shard);
    if unnamed(observed, error, shard) {
        return Some(said!(
            "records/",
            shard,
            ".jsonl may lack the version of ",
            shard,
            " the roles read names, which may be stamped up to ",
            shown(&(&number(read) + error))
        ));
    }
    let anchor = anchor(observed, shard);
    if let (Some(stop), Some(_)) = (reference_stop(read, stop), anchor) {
        let placed = rows.iter().any(|v| {
            later(checked_field(v, "time"), stop, error) == Some(false) && time(v) >= from
        });
        return (!placed).then(|| {
            said!(
                "records/",
                shard,
                ".jsonl covers no version of ",
                shard,
                " surely before the stop, so the shard's state at the stop is not read"
            )
        });
    }
    let before = rows
        .iter()
        .filter(|v| later(read, checked_field(v, "time"), error) == Some(true))
        .count();
    let last = before.checked_sub(1).map(|last| &rows[last]);
    let placed = anchor.is_none_or(|at| at <= before) || last.is_some_and(|v| time(v) >= from);
    (!placed).then(|| {
        said!(
            "records/",
            shard,
            ".jsonl covers no version of ",
            shard,
            " surely before the roles read, so a version ahead of the one the read names may follow \
             the read"
        )
    })
}

pub(super) fn records<'v>(observed: &'v Observed<'_>, shard: &Text) -> &'v [Value] {
    let rel = said!("records/", shard, ".jsonl");
    let rows = observed
        .files
        .get(&rel)
        .expect("the layout requires each shard's records");
    checked_list(rows)
}

pub(super) fn roles(evidence: &Evidence) -> &Value {
    evidence
        .file("injection/roles.json")
        .expect("the layout requires the roles")
}

fn stopped_report(evidence: &Evidence) -> Option<&Value> {
    let instance = checked_field(checked_member(evidence.package(), "target"), "instance");
    evidence.file("injection/stopped.json").filter(|stopped| {
        checked_field(stopped, "instance") == instance
            && *checked_text(checked_field(stopped, "state")) == "stopped"
    })
}

pub(super) fn stop_request(evidence: &Evidence) -> Option<&Value> {
    let instance = checked_field(checked_member(evidence.package(), "target"), "instance");
    evidence
        .file("injection/stop.json")
        .filter(|stop| checked_field(stop, "instance") == instance)
}

pub(super) fn role<'v>(evidence: &'v Evidence, shard: &Text) -> &'v Value {
    let roles = roles(evidence);
    let shard = shard.to_str().expect("a shard's name is ASCII");
    checked_field(checked_field(roles, "shards"), shard)
}

fn pins(evidence: &Evidence) -> BTreeMap<&Text, &Value> {
    members(checked_field(roles(evidence), "shards"))
}

/// `history` gives the reference versions of `shard` in the cut evidence, in commit order, and the
/// versions surely after them.
///
/// The reference is the roles mark's entry `pin` where the roles read `read` precedes `stop`, where
/// there is no stop, and where the shard has no anchor. The later versions then follow the shard's
/// anchor, or are every version with no anchor; of these a version stamped before the file's span
/// counts only where its stamp surely follows the read, and none counts where [`unnamed`] holds.
///
/// For a read at or after `stop` with an anchor, a version stamped before the file's span takes part
/// only where it is surely after `stop`. Of the versions that take part, the reference starts at the
/// last one surely before `stop`, or at the first if none qualifies, and extends through those whose
/// stamps [`later`] cannot order relative to `stop`. With no version taking part the reference is `pin`
/// and no version is later.
fn history(
    observed: &Observed<'_>,
    pin: &Value,
    read: &Value,
    stop: Option<&Value>,
    error: &Decimal,
    shard: &Text,
) -> History {
    let rows = records(observed, shard);
    let (from, _) = covered(observed, shard);
    let anchor = anchor(observed, shard);
    let Some(stop) = reference_stop(read, stop).filter(|_| anchor.is_some()) else {
        // The cut must preserve a prefix of the commit sequence for the anchor index to identify the
        // same record.
        let behind = rows
            .get(anchor.map_or(0, |at| at.saturating_add(1))..)
            .unwrap_or_default();
        let follows = |v: &&Value| {
            time(v) >= from || later(read, checked_field(v, "time"), error) == Some(false)
        };
        let after = if unnamed(observed, error, shard) {
            Vec::new()
        } else {
            behind.iter().filter(follows).cloned().collect()
        };
        return History {
            refs: vec![pin.clone()],
            after,
        };
    };
    let rows: Vec<&Value> = rows
        .iter()
        .filter(|v| time(v) >= from || later(checked_field(v, "time"), stop, error) == Some(true))
        .collect();
    if rows.is_empty() {
        return History {
            refs: vec![pin.clone()],
            after: Vec::new(),
        };
    }
    let sides: Vec<Option<bool>> = rows
        .iter()
        .map(|v| later(checked_field(v, "time"), stop, error))
        .collect();
    // Using counts as slice boundaries requires `sides` to group records in order: surely before,
    // undecided, then surely after.
    let count = |side| sides.iter().filter(|found| **found == Some(side)).count();
    let first = count(false).saturating_sub(1);
    let after = (rows.len() - count(true)).max(first + 1);
    let versions = |rows: &[&Value]| rows.iter().map(|v| (*v).clone()).collect();
    History {
        refs: versions(&rows[first..after]),
        after: versions(&rows[after..]),
    }
}

/// `takeover_write` gives the versions of `shard` in the cut evidence, in commit order, from the first
/// version whose stamp follows the roles read and whose owner differs from the target. If no version
/// qualifies, `takeover_write` returns an empty list.
pub fn takeover_write(observed: &Observed<'_>, shard: &Text) -> Vec<Value> {
    let read = time(roles(observed.evidence()));
    let target = checked_field(checked_member(observed.package(), "target"), "host");
    let rows = records(observed, shard);
    let from = rows
        .iter()
        .position(|v| read < time(v) && checked_field(v, "owner") != target);
    rows[from.unwrap_or(rows.len())..].to_vec()
}

/// `placed` runs `finding(shard, reference, later versions)` over every shard's [`History`], for a rule
/// whose findings on a shard never grow as its reference moves later. The first list holds the findings
/// on the last reference version. If `finding` returns an empty list for the last reference version of
/// a shard with several, the second list holds its findings on the first, each marked as holding if the
/// stop precedes them.
pub fn placed(
    facts: &Facts,
    mut finding: impl FnMut(&Text, &Value, &[Value]) -> Vec<Text>,
) -> (Vec<Text>, Vec<Text>) {
    let (mut sure, mut unsure) = (Vec::new(), Vec::new());
    for (shard, history) in &facts.history {
        let (refs, after) = (history.refs(), history.after());
        let last = finding(
            shard,
            refs.last().expect("a history holds a reference"),
            after,
        );
        if last.is_empty() && refs.len() > 1 {
            let rest: Vec<Value> = refs[1..].iter().chain(after).cloned().collect();
            unsure.extend(finding(shard, &refs[0], &rest).into_iter().map(|detail| {
                said!(
                    detail,
                    ", if the stop precedes each version of ",
                    shard,
                    " within the clock error of it"
                )
            }));
        }
        sure.extend(last);
    }
    (sure, unsure)
}

/// A rule's result.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Word {
    Held,
    Disproven,
    Unobserved,
}

impl Word {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Held => "held",
            Self::Disproven => "disproven",
            Self::Unobserved => "unobserved",
        }
    }
}

/// A rule's result, its details, and whether its guardrail was met.
pub type RuleResult = (Word, Vec<Text>, bool);

pub fn found_or_held(found: Vec<Text>, held: Text, met: bool, unknown: Vec<Text>) -> RuleResult {
    if !found.is_empty() {
        (Word::Disproven, found, met)
    } else if !unknown.is_empty() {
        (Word::Unobserved, unknown, false)
    } else {
        (Word::Held, vec![held], false)
    }
}

/// `Reach` holds the reach oracle's unmet conditions, empty when it is met, and whether the stop is shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reach {
    unmet: Vec<Text>,
    shown: bool,
}

impl Reach {
    pub fn unmet(&self) -> &[Text] {
        &self.unmet
    }

    pub fn shown(&self) -> bool {
        self.shown
    }
}

/// `reach` lists unmet conditions from [`roles_reach`] first, then unmet stop conditions. A stop request
/// matches the control plane's record when their `instance` and `identity` fields agree and their times
/// differ by at most `clock_error_seconds`.
///
/// # Panics
///
/// When `evidence` holds a package or a file off the layout, which [`load_evidence`] refuses.
///
/// [`load_evidence`]: super::load_evidence
pub fn reach(evidence: &Evidence) -> Reach {
    let p = evidence.package();
    let roles = roles(evidence);
    let mut unmet = roles_reach(checked_object(roles), p);
    let instance = checked_field(checked_member(p, "target"), "instance");
    let error = number(checked_member(p, "clock_error_seconds"));
    let stop = evidence.file("injection/stop.json");
    let read = checked_field(roles, "time");
    let mut unshown = Vec::new();
    match stop_request(evidence) {
        None => unshown.push(said!(
            "no stop request of the target's instance ",
            str_of(instance),
            " stands in injection/stop.json"
        )),
        Some(stop) if number(read) >= time(stop) => {
            unshown.push(said!("the roles were read at or after the stop"));
        }
        Some(_) if number(read) < number(checked_field(checked_member(p, "baseline"), "start")) => {
            unshown.push(said!(
                "the baseline and run windows leave part of the span from the roles read to the stop \
                 unobserved"
            ));
        }
        Some(stop) => unshown.extend(between(evidence, read, checked_field(stop, "time"), &error)),
    }
    unshown.extend(report_problem(evidence, stop, &error));
    let shown = unshown.is_empty();
    unmet.extend(unshown);
    Reach { unmet, shown }
}

/// `report_problem` returns the first failed check of the stopped report against the stop request `stop`
/// in this order, or `None` if all checks pass: a report of the target's instance stopped; a record of the
/// request with the request's instance and identity and a time within `error` of the request's; a report
/// read in [the request, the run window's end).
fn report_problem(evidence: &Evidence, stop: Option<&Value>, error: &Decimal) -> Option<Text> {
    let p = evidence.package();
    let Some(stopped) = stopped_report(evidence) else {
        let instance = checked_field(checked_member(p, "target"), "instance");
        return Some(said!(
            "injection/stopped.json shows no report of instance ",
            str_of(instance),
            " stopped"
        ));
    };
    let request = checked_field(stopped, "request");
    let matched = stop.filter(|stop| {
        let (asked, at) = (time(request), time(stop));
        ["instance", "identity"]
            .iter()
            .all(|key| checked_field(request, key) == checked_field(stop, key))
            && &asked - &at <= *error
            && &at - &asked <= *error
    });
    let Some(stop) = matched else {
        return Some(said!(
            "the control plane's record of the stop request names another instance or identity \
             than injection/stop.json, or a time beyond the clock error of its"
        ));
    };
    let seen = time(stopped);
    let end = number(checked_field(checked_member(p, "run"), "end"));
    (!(time(stop) <= seen && seen < end)).then(|| {
        said!(
            "the report of the instance stopped was read at ",
            str_of(checked_field(stopped, "time")),
            ", outside [the stop, the run window's end)"
        )
    })
}

/// `between` reports coverage gaps before role mismatches. It checks each shard's coverage against the
/// span from the roles read at `read` less `error` to the stop request at `stop` plus `error`, then
/// each version inside the span from the read to the request,
/// or within the clock error of either end, against the owner and standby of the roles mark.
fn between(evidence: &Evidence, read: &Value, stop: &Value, error: &Decimal) -> Vec<Text> {
    let p = evidence.package();
    let coverage = members(
        evidence
            .file("coverage.json")
            .expect("the layout requires the coverage"),
    );
    let mut unmet = Vec::new();
    let (read_at, stop_at) = (number(read), number(stop));
    let (low, high) = (&read_at - error, &stop_at + error);
    let widened = if error.is_zero() {
        ""
    } else {
        ", widened by the clock error"
    };
    for shard in shards(p) {
        let span = coverage[&said!("records/", shard, ".jsonl")];
        let (from, to) = (checked_field(span, "from"), checked_field(span, "to"));
        if number(from) > low || number(to) < high {
            unmet.push(said!(
                "the collection of records/",
                shard,
                ".jsonl spans [",
                str_of(from),
                ", ",
                str_of(to),
                "], short of the span from the roles read to the stop",
                widened
            ));
        }
    }
    for shard in shards(p) {
        let rel = said!("records/", shard, ".jsonl").to_string();
        let rows = evidence
            .file(&rel)
            .expect("the layout requires each shard's records");
        let pin = role(evidence, shard);
        let fields = ["owner", "standby"];
        for v in checked_list(rows) {
            let at = checked_field(v, "time");
            if later(read, at, error) != Some(true)
                && later(at, stop, error) != Some(true)
                && fields
                    .iter()
                    .any(|key| checked_field(v, key) != checked_field(pin, key))
            {
                unmet.push(said!(
                    "shard ",
                    shard,
                    " names owner ",
                    str_of(checked_field(v, "owner")),
                    " and standby ",
                    str_of(checked_field(v, "standby")),
                    " at ",
                    str_of(at),
                    ", between the roles read and the stop or within the clock error of either"
                ));
            }
        }
    }
    unmet
}

#[derive(Debug)]
pub struct Reading<'a> {
    observed: Observed<'a>,
    facts: Facts,
    reach: Reach,
}

impl<'a> Reading<'a> {
    pub fn observed(&self) -> &Observed<'a> {
        &self.observed
    }

    pub fn facts(&self) -> &Facts {
        &self.facts
    }

    pub fn budgets(&self) -> &[(&'static str, Budget)] {
        self.facts.budgets()
    }

    pub fn reach(&self) -> &Reach {
        &self.reach
    }
}

/// `reading` interprets the cut evidence using the supplied catalog budgets. `budgets` must come from a
/// catalog that passed [`gd2_entry`]. `reading` checks `budgets` with [`bounds`].
///
/// # Errors
///
/// `reading` returns the first applicable refusal in this order: `injection/roles.json` names another
/// package digest; the first budget [`bounds`] refuses; package shards, in the package's order, whose
/// every reference version names the target as owner, that have no witness key and that stand outside
/// [`Facts::unplaced`] (a reference can
/// differ from [`Facts::owned`] under a roles read at or after the stop); and, under a met reach alone,
/// witness keys on shards the target did not own, sorted.
///
/// # Panics
///
/// When `evidence` holds a package or a file off the layout, which [`load_evidence`] refuses.
///
/// [`gd2_entry`]: super::gd2_entry
/// [`load_evidence`]: super::load_evidence
pub fn reading<'a>(evidence: &'a Evidence, budgets: &Object) -> Result<Reading<'a>, Refusal> {
    let p = evidence.package();
    let roles = roles(evidence);
    need(
        *checked_text(checked_field(roles, "package_sha256")) == evidence.package_sha256(),
        || said!("package.json differs from the digest in injection/roles.json"),
    )?;
    let target = checked_object(checked_member(p, "target"));
    let host = checked_member(target, "host");
    let pins = pins(evidence);
    let given = |key: &str| -> Vec<Text> {
        shards(p)
            .filter(|shard| checked_field(pins[shard], key) == host)
            .cloned()
            .collect()
    };
    let owned = given("owner");
    let witness = checked_list(checked_member(p, "witness"));
    let keyed: BTreeSet<Text> = witness
        .iter()
        .map(|w| checked_text(checked_field(w, "shard")).clone())
        .collect();
    let error = number(checked_member(p, "clock_error_seconds"));
    let seen = observed(evidence);
    let stop = stopped_report(evidence).map(|stopped| checked_field(stopped, "time").clone());
    let budgets = bounds(budgets, evidence)?;
    let WitnessFacts {
        requested,
        first_hit,
        undecided,
        never,
    } = witness_facts(&seen, stop.as_ref(), &error);
    let write = owned
        .iter()
        .map(|s| (s.clone(), takeover_write(&seen, s)))
        .collect();
    let read = checked_field(roles, "time");
    let late = reference_stop(read, stop.as_ref());
    let mark = late.unwrap_or(read).clone();
    let histories: Vec<(Text, History)> = shards(p)
        .map(|shard| {
            let found = history(&seen, pins[shard], read, stop.as_ref(), &error, shard);
            (shard.clone(), found)
        })
        .collect();
    let unplaced: BTreeSet<Text> = shards(p)
        .filter(|shard| {
            let Some(stop) = late else {
                return false;
            };
            if anchor(&seen, shard).is_some() {
                unread_reference(&seen, Some(stop), &error, shard).is_some()
            } else {
                unnamed(&seen, &error, shard) || covered(&seen, shard).0 > &number(stop) - &error
            }
        })
        .cloned()
        .collect();
    let held: Vec<Value> = histories
        .iter()
        .filter(|(shard, found)| {
            let theirs = |v: &Value| checked_field(v, "owner") == host;
            found.refs.iter().all(theirs) && !keyed.contains(shard) && !unplaced.contains(shard)
        })
        .map(|(shard, _)| Value::String(shard.clone()))
        .collect();
    let facts = Facts {
        target: checked_text(host).clone(),
        stood: given("standby"),
        owned,
        stop,
        mark,
        error,
        requested,
        first_hit,
        undecided,
        budgets,
        never,
        write,
        history: histories,
        unplaced,
    };
    need(held.is_empty(), || {
        said!(
            "owned shards ",
            repr(&Value::Array(held)),
            " have no witness key"
        )
    })?;
    let reach = reach(evidence);
    let owned: BTreeSet<&Text> = facts.owned.iter().collect();
    let stray: Vec<Text> = keyed
        .iter()
        .filter(|s| !owned.contains(s))
        .cloned()
        .collect();
    need(!reach.unmet.is_empty() || stray.is_empty(), || {
        said!(
            "witness keys name shards ",
            sorted(stray),
            " the target did not own"
        )
    })?;
    Ok(Reading {
        observed: seen,
        facts,
        reach,
    })
}

struct WitnessFacts {
    requested: BTreeSet<Text>,
    first_hit: Object,
    undecided: BTreeSet<Text>,
    never: Vec<Text>,
}

/// `witness_facts` includes each cut witness row inside the run window and each row within the clock
/// error of `stop`. The returned `WitnessFacts` has these fields:
///
/// - the keys a row surely after `stop` requests, less each undecided key;
/// - each key's first `hit` row surely after `stop`, in file order, including hits for undecided keys;
/// - the undecided keys: those with a hit, or with their only GETs, within the clock error of `stop`;
/// - a sentence for each package key never requested, in the package's order, then one for each
///   undecided key.
///
/// With no stop, every row counts as surely after it.
fn witness_facts(seen: &Observed<'_>, stop: Option<&Value>, error: &Decimal) -> WitnessFacts {
    let witness = checked_list(checked_member(seen.package(), "witness"));
    let rows = checked_list(seen.file("witness.jsonl").expect("the layout requires it"));
    let run = checked_member(seen.package(), "run");
    let (start, end) = (
        number(checked_field(run, "start")),
        number(checked_field(run, "end")),
    );
    let in_run = |row: &Value| {
        let at = time(row);
        start <= at && at < end
    };
    let sides: Vec<(&Value, Option<bool>)> = rows
        .iter()
        .map(|row| {
            let side = stop.map_or(Some(true), |stop| {
                later(checked_field(row, "time"), stop, error)
            });
            (row, side)
        })
        .filter(|(row, side)| in_run(row) || side.is_none())
        .collect();
    fn key(row: &Value) -> &Text {
        checked_text(checked_field(row, "key"))
    }
    let hit = |row: &Value| *checked_text(checked_field(row, "outcome")) == "hit";
    let asked = sides
        .iter()
        .filter(|(_, side)| *side == Some(true))
        .map(|(row, _)| *row);
    let surely: BTreeSet<&Text> = asked.clone().map(key).collect();
    let blurred: BTreeSet<Text> = sides
        .iter()
        .filter(|(row, side)| side.is_none() && (hit(row) || !surely.contains(key(row))))
        .map(|(row, _)| key(row).clone())
        .collect();
    let mut first_hit = Object::new();
    let mut hits = BTreeSet::new();
    for row in asked.filter(|row| hit(row)) {
        if hits.insert(key(row)) {
            first_hit.insert(key(row).clone(), row.clone());
        }
    }
    let requested: BTreeSet<Text> = surely
        .into_iter()
        .filter(|key| !blurred.contains(*key))
        .cloned()
        .collect();
    let mut never: Vec<Text> = witness
        .iter()
        .map(key)
        .filter(|key| !requested.contains(*key) && !blurred.contains(*key))
        .map(|key| said!("witness key ", key, " is never requested"))
        .collect();
    never.extend(blurred.iter().map(|key| {
        said!(
            "witness key ",
            key,
            " has a hit, or its only GETs, within the clock error of the stop"
        )
    }));
    WitnessFacts {
        requested,
        first_hit,
        undecided: blurred,
        never,
    }
}

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
