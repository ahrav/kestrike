//! What the game-day judge's eleven rules read from one loaded evidence directory: the evidence cut at the
//! end of observation, the budgets, facts about the stop, each shard and each witness key, and the reach.
//! [`reading`] returns these rule inputs or the judge's first refusal.
//!
//! [`inside`] compares timestamps as decimal values.

use std::collections::{BTreeMap, BTreeSet};

use super::evidence::{Evidence, layout_of};
use super::order::{ends_observation, later};
use super::package::{number, shards};
use super::reach::roles_reach;
use super::refusal::{Refusal, need, said};
use super::schema::{
    Names, Scalar, Schema, checked_field, checked_list, checked_member, checked_object,
    checked_text, conform, sorted,
};
use crate::decimal::Decimal;
use crate::json::{Object, Value};
use crate::python::{repr, str_of};
use crate::text::Text;

/// The budgets that bound GD-2's hypothesis clauses, in the clauses' order.
pub const BUDGETS: [&str; 2] = ["re-enrollment-drain", "origin-load"];

/// `Observed` is a loaded evidence directory cut at [`end`](Self::end): it retains a row of another
/// `.jsonl` file, and an activation in `activations.jsonl`, when its time is below the end. Other files
/// retain their loaded values.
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
    pub fn evidence(&self) -> &'a Evidence {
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

    /// The `to` of each span of `coverage.json` that ends below the end, in the order of `coverage.json`.
    pub fn short(&self) -> &Object {
        &self.short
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
                let mut row = checked_object(row).clone();
                let made = checked_list(checked_member(&row, "activations"));
                let made = made.iter().filter(|a| below(a)).cloned().collect();
                row.insert("activations", Value::Array(made));
                Value::Object(row)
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

fn time(row: &Value) -> Decimal {
    number(checked_field(row, "time"))
}

pub fn inside(t: &Value, span: &Value) -> bool {
    let t = number(t);
    number(checked_field(span, "start")) <= t && t < number(checked_field(span, "end"))
}

/// `in_run` preserves input order.
pub fn in_run<'v>(observed: &Observed<'_>, rows: &'v [Value]) -> Vec<&'v Value> {
    let run = checked_member(observed.package(), "run");
    rows.iter()
        .filter(|row| inside(checked_field(row, "time"), run))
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
pub fn bounds(budgets: &Object, p: &Object) -> Result<Vec<(&'static str, Budget)>, Refusal> {
    let working = checked_object(checked_member(p, "working_budgets"));
    let positive = Schema::scalar(Scalar::Positive);
    let mut used = Vec::new();
    for budget in BUDGETS {
        let value = match budgets.get(budget) {
            Some(Value::Object(entry)) => entry.get("value"),
            _ => None,
        };
        let value = value.filter(|value| {
            **value == Value::Null || conform(value, &positive, &Text::new(), &Names::new()).is_ok()
        });
        let value = value.ok_or_else(|| {
            Refusal::new(said!(
                "the catalog holds no budget ",
                budget,
                " with a null or positive value"
            ))
        })?;
        let (value, source) = match (value, working.get(budget)) {
            (Value::Null, Some(working)) => (Some(working.clone()), Some("package")),
            (Value::Null, None) => (None, None),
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

/// `Facts` groups stop, shard, and witness-key data for the target.
#[derive(Clone, Debug)]
pub struct Facts {
    target: Text,
    owned: Vec<Text>,
    stood: Vec<Text>,
    stop: Option<Value>,
    read: Value,
    error: Decimal,
    requested: BTreeSet<Text>,
    first_hit: Object,
    budgets: Vec<(&'static str, Budget)>,
    never: Vec<Text>,
    write: Vec<(Text, Vec<Value>)>,
    history: Vec<(Text, History)>,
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

    pub fn budgets(&self) -> &[(&'static str, Budget)] {
        &self.budgets
    }

    pub fn bound(&self, name: &str) -> Option<&Value> {
        let found = self.budgets.iter().find(|(budget, _)| *budget == name);
        found.and_then(|(_, budget)| budget.value())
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

    /// `after_ref` compares stamp `t` with `stop` when the roles read is at or after `stop`, and
    /// otherwise with the roles read, which `t` must strictly follow; it preserves `None` from [`later`].
    pub fn after_ref(&self, t: &Value) -> Option<bool> {
        match &self.stop {
            Some(stop) if number(&self.read) >= number(stop) => later(t, stop, &self.error),
            _ => later(t, &self.read, &self.error)
                .map(|after| after && number(t) > number(&self.read)),
        }
    }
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

pub(super) fn role<'v>(evidence: &'v Evidence, shard: &Text) -> &'v Value {
    let roles = roles(evidence);
    let shard = shard.to_str().expect("a shard's name is ASCII");
    checked_field(checked_field(roles, "shards"), shard)
}

/// `history` gives the reference versions of `shard` in the cut evidence, in commit order, and the
/// versions surely after them. With no stop, or a roles read before it, the reference is the roles mark's
/// entry and the later versions follow the shard's anchor, every version where the shard has no anchor.
/// Under a roles read at or after the stop, the reference runs from the last version surely before the
/// stop, or the first version where none is, through each version within the clock error of the stop.
/// A shard with no version gives the roles mark's entry and no later version.
pub fn history(observed: &Observed<'_>, facts: &Facts, shard: &Text) -> History {
    let rows = records(observed, shard);
    let pin = || vec![role(observed.evidence, shard).clone()];
    let stop = facts
        .stop
        .as_ref()
        .filter(|stop| number(&facts.read) >= number(stop));
    let Some(stop) = stop else {
        let anchor = observed.evidence.anchors().get(shard).copied().flatten();
        let from = anchor.map_or(0, |at| at.saturating_add(1));
        let after = rows.get(from..).unwrap_or_default().to_vec();
        return History { refs: pin(), after };
    };
    if rows.is_empty() {
        return History {
            refs: pin(),
            after: Vec::new(),
        };
    }
    let sides: Vec<Option<bool>> = rows
        .iter()
        .map(|v| later(checked_field(v, "time"), stop, &facts.error))
        .collect();
    let count = |side| sides.iter().filter(|found| **found == Some(side)).count();
    let first = count(false).saturating_sub(1);
    let after = (rows.len() - count(true)).max(first + 1);
    History {
        refs: rows[first..after].to_vec(),
        after: rows[after..].to_vec(),
    }
}

/// `takeover_write` gives the versions of `shard` in the cut evidence, in commit order, from the first
/// version whose stamp follows the roles read and whose owner differs from the target. If no version
/// qualifies, `takeover_write` returns an empty list.
pub fn takeover_write(observed: &Observed<'_>, shard: &Text) -> Vec<Value> {
    let roles = roles(observed.evidence);
    let read = number(checked_field(roles, "time"));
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

/// `Word` represents a rule's verdict.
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

pub type Verdict = (Word, Vec<Text>, bool);

/// `found_or_held` returns a rule's verdict, supporting text, and whether the rule meets its guardrail.
pub fn found_or_held(found: Vec<Text>, held: Text, met: bool, unknown: Vec<Text>) -> Verdict {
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
    let run = checked_member(p, "run");
    let mut unshown = Vec::new();
    match stop.filter(|stop| checked_field(stop, "instance") == instance) {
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
    if let Some(stopped) = stopped_report(evidence) {
        let request = checked_field(stopped, "request");
        let matched = stop.filter(|stop| {
            let (asked, at) = (number(checked_field(request, "time")), time(stop));
            ["instance", "identity"]
                .iter()
                .all(|key| checked_field(request, key) == checked_field(stop, key))
                && &asked - &at <= error
                && &at - &asked <= error
        });
        match matched {
            None => unshown.push(said!(
                "the control plane's record of the stop request names another instance or identity \
                 than injection/stop.json, or a time beyond the clock error of its"
            )),
            Some(stop) => {
                let seen = time(stopped);
                if !(time(stop) <= seen && seen < number(checked_field(run, "end"))) {
                    unshown.push(said!(
                        "the report of the instance stopped was read at ",
                        str_of(checked_field(stopped, "time")),
                        ", outside [the stop, the run window's end)"
                    ));
                }
            }
        }
    } else {
        unshown.push(said!(
            "injection/stopped.json shows no report of instance ",
            str_of(instance),
            " stopped"
        ));
    }
    let shown = unshown.is_empty();
    unmet.extend(unshown);
    Reach { unmet, shown }
}

/// `between` reports coverage gaps before role mismatches. It checks each shard's coverage against the
/// span from the roles read at `read` to the stop at `stop`, then each version inside that span, or
/// within the clock error of either end, against the owner and standby of the roles mark.
fn between(evidence: &Evidence, read: &Value, stop: &Value, error: &Decimal) -> Vec<Text> {
    let p = evidence.package();
    let coverage = evidence
        .file("coverage.json")
        .expect("the layout requires the coverage");
    let mut unmet = Vec::new();
    for shard in shards(p) {
        let span = checked_field(coverage, &said!("records/", shard, ".jsonl").to_string());
        let (from, to) = (checked_field(span, "from"), checked_field(span, "to"));
        if number(from) > number(read) || number(to) < number(stop) {
            unmet.push(said!(
                "the collection of records/",
                shard,
                ".jsonl spans [",
                str_of(from),
                ", ",
                str_of(to),
                "], short of the span from the roles read to the stop"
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

/// # Errors
///
/// `reading` checks `package_sha256` in `injection/roles.json` before calling [`bounds`], so a digest
/// mismatch takes precedence over a budget refusal. `reading` returns the first refusal.
///
/// # Panics
///
/// When `evidence` holds a package or a file off the layout, which [`load_evidence`] refuses.
///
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
    let given = |key: &str| -> Vec<Text> {
        shards(p)
            .filter(|shard| checked_field(role(evidence, shard), key) == host)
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
    let budgets = bounds(budgets, p)?;
    let (requested, first_hit, never) = witness_facts(&seen, stop.as_ref(), &error);
    let write = owned
        .iter()
        .map(|s| (s.clone(), takeover_write(&seen, s)))
        .collect();
    let mut facts = Facts {
        target: checked_text(host).clone(),
        stood: given("standby"),
        owned,
        stop,
        read: checked_field(roles, "time").clone(),
        error,
        requested,
        first_hit,
        budgets,
        never,
        write,
        history: Vec::new(),
    };
    facts.history = shards(p)
        .map(|shard| (shard.clone(), history(&seen, &facts, shard)))
        .collect();
    let held: Vec<Value> = facts
        .history
        .iter()
        .filter(|(shard, history)| {
            let theirs = |v: &Value| checked_field(v, "owner") == host;
            history.refs.iter().all(theirs) && !keyed.contains(shard)
        })
        .map(|(shard, _)| Value::String(shard.clone()))
        .collect();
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

/// For witness rows in the run window, `witness_facts` returns the keys a row surely after `stop`
/// requests, less each undecided key; each key's first `hit` row among those rows, in file order; and a
/// sentence for each package key never requested, in the package's order, then one for each undecided
/// key, sorted.
fn witness_facts(
    seen: &Observed<'_>,
    stop: Option<&Value>,
    error: &Decimal,
) -> (BTreeSet<Text>, Object, Vec<Text>) {
    let witness = checked_list(checked_member(seen.package(), "witness"));
    let rows = checked_list(seen.file("witness.jsonl").expect("the layout requires it"));
    let rows = in_run(seen, rows);
    let side = |row: &Value| {
        stop.map_or(Some(true), |stop| {
            later(checked_field(row, "time"), stop, error)
        })
    };
    let key = |row: &Value| checked_text(checked_field(row, "key")).clone();
    let hit = |row: &Value| *checked_text(checked_field(row, "outcome")) == "hit";
    let asked: Vec<&Value> = rows
        .iter()
        .copied()
        .filter(|row| side(row) == Some(true))
        .collect();
    let surely: BTreeSet<Text> = asked.iter().map(|row| key(row)).collect();
    let blurred: BTreeSet<Text> = rows
        .iter()
        .filter(|row| side(row).is_none() && (hit(row) || !surely.contains(&key(row))))
        .map(|row| key(row))
        .collect();
    let mut first_hit = Object::new();
    for row in asked.iter().filter(|row| hit(row)) {
        if first_hit.get_text(&key(row)).is_none() {
            first_hit.insert(key(row), (*row).clone());
        }
    }
    let requested: BTreeSet<Text> = surely.difference(&blurred).cloned().collect();
    let mut never: Vec<Text> = witness
        .iter()
        .map(key)
        .filter(|key| !requested.contains(key) && !blurred.contains(key))
        .map(|key| said!("witness key ", key, " is never requested"))
        .collect();
    never.extend(blurred.iter().map(|key| {
        said!(
            "witness key ",
            key,
            " has a hit, or its only GETs, within the clock error of the stop"
        )
    }));
    (requested, first_hit, never)
}

#[cfg(test)]
#[path = "facts_tests.rs"]
mod tests;
