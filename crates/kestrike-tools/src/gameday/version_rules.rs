//! GD-2 rules evaluate shard versions and host activations. Each takes a cut of the evidence and the
//! facts, both from one [`reading`] of one evidence. `takeover` and `one_owner_per_tenure` join the cut's
//! rows, roles mark and activations with the facts' writes, histories and clock reference; the other
//! three rules read the facts alone. A rule trusts that pairing: handed a cut and facts from two
//! readings of evidence with the same shard names, it grades the one against the other and returns a word
//! neither evidence supports.
//!
//! Each rule evaluates only the rows the cut retained and reads the cut's `end` and `restored` as it is
//! handed them. Where the caller sets `restored`, `takeover` leaves the end state unread. A rule keeps a
//! finding over a file that starts late or ends early where no completion undoes it, as
//! [`facts`](super::facts) states: the histories hold what every completion gives, and `takeover` and
//! `one_owner_per_tenure` ask [`Observed::lacks`] for the versions on which their other findings rest. A
//! finding that a completion undoes is an unknown.
//!
//! A finding outranks an unknown, as [`found_or_held`] decides. Each rule returns a [`RuleResult`] and
//! refuses nothing; its word covers only the rows it is handed. The reach and the coverage of the files
//! a rule reads are the caller's to grade, so a rule's `Held` alone does not show that the evidence it
//! needs was collected.
//!
//! Details use Python's `str` for numbers and Python's `repr` for versions, in their lines' member
//! order, and for lists of names. A quoted name in a version or in a list of names holds a code point
//! that Unicode 13.0 leaves unassigned as itself, where Python 3.9 escapes it.
//!
//! `takeover` also reads the `from` of each owned shard's coverage span, to choose the end state it
//! checks; grading the coverage stays the caller's.
//!
//! [`reading`]: super::reading

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Bound;

use super::facts::{
    Facts, Observed, RuleResult, covered, found_or_held, placed, records, records_rel, role, roles,
    stop_request,
};
use super::order::{later, time};
use super::package::number;
use super::refusal::said;
use super::schema::{
    checked_field, checked_list, checked_member, checked_object, checked_text, sorted,
};
use crate::decimal::Decimal;
use crate::json::{Integer, Value};
use crate::python::{repr, str_of};
use crate::text::Text;

type Tenure<'v> = (&'v Text, &'v Integer, &'v Integer);

type Activation<'v> = (&'v Text, &'v Integer, &'v Integer);

fn count(value: &Value) -> &Integer {
    match value {
        Value::Integer(integer) => integer,
        other => panic!("the schema made {other:?} a count"),
    }
}

/// `takeover` checks each shard the target owned at the roles read. Where `restored` is unset, the
/// shard's end state must name the roles mark's standby as owner and match the mark's generation and
/// volume; where `restored` is set, `takeover` skips that check. The end state is the last cut version
/// stamped at or
/// after the `from` of the file's coverage span, or the roles mark's entry with no such version: the
/// collection can lack a version that follows one stamped before the span. An end state that a version
/// missing from the shard's own file can follow is an unknown. Each version from the
/// shard's takeover write on must
/// name the mark's generation and volume. The guardrail is never met. A `Held` covers the versions the
/// cut retained; the caller grades the coverage of the records files.
///
/// The end state's sentence writes the version or the entry as Python's `repr` writes a dict, with one
/// difference: a code point that Unicode 13.0 leaves unassigned stands as itself in a quoted name,
/// where Python 3.9 escapes it.
///
/// # Panics
///
/// When the roles mark or the records of `observed` lack a shard that `facts` names owned, which a cut
/// and facts from one [`reading`] exclude, or when the evidence is off the layout.
///
/// [`reading`]: super::reading
pub fn takeover(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let mut wrong = Vec::new();
    let mut unsure = Vec::new();
    for s in facts.owned() {
        let before = role(observed.evidence(), s);
        let pinned = (
            checked_field(before, "generation"),
            checked_field(before, "volume"),
        );
        let (from, _) = covered(observed, s);
        let in_span = records(observed, s).iter().rev().find(|v| time(v) >= from);
        let last = in_span.unwrap_or(before);
        let ends = |v: &Value| {
            checked_field(v, "owner") == checked_field(before, "standby")
                && (checked_field(v, "generation"), checked_field(v, "volume")) == pinned
        };
        if !observed.restored() && !ends(last) {
            let detail = said!(
                s,
                " ends the run window as ",
                str_of(last),
                ", not owned by ",
                str_of(checked_field(before, "standby")),
                " at generation ",
                str_of(pinned.0),
                " and volume ",
                str_of(pinned.1)
            );
            let low = in_span.map_or(from, time);
            if lacks_version(observed, s, Bound::Included(low)) {
                &mut unsure
            } else {
                &mut wrong
            }
            .push(detail);
        }
        let write = facts
            .write(s)
            .expect("the facts hold each owned shard's write");
        for v in write {
            if (checked_field(v, "generation"), checked_field(v, "volume")) != pinned {
                wrong.push(said!(
                    s,
                    " names generation ",
                    str_of(checked_field(v, "generation")),
                    " and volume ",
                    str_of(checked_field(v, "volume")),
                    " at ",
                    str_of(checked_field(v, "time")),
                    ", from its takeover write on, not ",
                    str_of(pinned.0),
                    " and ",
                    str_of(pinned.1)
                ));
            }
        }
    }
    let owned = facts.owned().iter().cloned().map(Value::String).collect();
    let held = said!(
        "each owned shard ",
        repr(&Value::Array(owned)),
        " is taken over and ends owned by its standby at its generation and volume"
    );
    found_or_held(wrong, held, false, unsure)
}

/// Whether the file of `shard` can lack a version stamped from `low` to the end of observation.
fn lacks_version(observed: &Observed<'_>, shard: &Text, low: Bound<Decimal>) -> bool {
    observed.lacks(
        &records_rel(shard),
        (low, Bound::Excluded(observed.end().clone())),
    )
}

/// `others_keep_owner` checks each shard the target owns in none of its reference versions: each later
/// version names the owner of the last reference version, and names the target as standby only where
/// the last reference version does. A shard has several reference versions only
/// under a roles read at or after the stop; an owner change among them reads neither a finding nor an
/// unknown, since the later versions compare with the last reference alone. The guardrail is met where a
/// shard whose owner changed names the target as standby in none of its reference versions and stands
/// outside [`Facts::unplaced`]; a later version that names the target as standby meets none. The rule
/// reads `facts`
/// alone. Several reference versions mean the roles read was at or after the stop, which the caller
/// grades through the reach.
pub fn others_keep_owner(_observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let target = Value::String(facts.target().clone());
    let mut changed = Vec::new();
    for (s, history) in facts.history() {
        let refs = history.refs();
        if refs.iter().any(|r| *checked_field(r, "owner") == target) {
            continue;
        }
        let roleless = refs.iter().all(|r| *checked_field(r, "standby") != target)
            && !facts.unplaced().contains(s);
        let last = refs.last().expect("a history holds a reference");
        let (owner, standby) = (checked_field(last, "owner"), checked_field(last, "standby"));
        for v in history.after() {
            if checked_field(v, "owner") != owner {
                let detail = said!(
                    s,
                    " names owner ",
                    str_of(checked_field(v, "owner")),
                    " at ",
                    str_of(checked_field(v, "time")),
                    ", not ",
                    str_of(owner)
                );
                changed.push((roleless, detail));
            }
            if *standby != target && *checked_field(v, "standby") == target {
                let detail = said!(
                    s,
                    " names standby ",
                    str_of(&target),
                    " at ",
                    str_of(checked_field(v, "time")),
                    ", the stopped host, not ",
                    str_of(standby)
                );
                changed.push((false, detail));
            }
        }
    }
    let met = changed.iter().any(|(roleless, _)| *roleless);
    let found = changed.into_iter().map(|(_, detail)| detail).collect();
    let held = said!("every shard the target did not own keeps its owner");
    found_or_held(found, held, met, Vec::new())
}

/// `no_generation_change` checks that each version [`placed`] gives after a shard's reference version
/// names the reference's generation; its unknowns are those [`placed`] gives. Any finding meets the
/// guardrail. The rule reads `facts` alone.
pub fn no_generation_change(_observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let (found, unsure) = placed(facts, |s, base, later| {
        let generation = checked_field(base, "generation");
        later
            .iter()
            .filter(|v| checked_field(v, "generation") != generation)
            .map(|v| {
                said!(
                    s,
                    " reads generation ",
                    str_of(checked_field(v, "generation")),
                    " at ",
                    str_of(checked_field(v, "time")),
                    ", not ",
                    str_of(generation)
                )
            })
            .collect()
    });
    let held = said!("no shard's generation changes after its reference version");
    found_or_held(found, held, true, unsure)
}

/// `changes_hands_once` counts a shard's changes of owner over its reference version and the versions
/// [`placed`] gives after it; more than one change is a finding, and any finding meets the guardrail.
/// Its unknowns are those [`placed`] gives, where several reference versions lie within the clock error
/// of the stop. Where the state at the stop is unknown, the count is the least over the places of the
/// version that the roles read names, a state of the shard behind the stop. Over a file that can lack a
/// version the sentence gives the count as the least that holds.
pub fn changes_hands_once(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let (found, unsure) = placed(facts, |s, base, later| {
        let history = facts
            .history_of(s)
            .expect("the facts hold each shard's history");
        let changes = |order: Vec<&Value>| {
            let owners = order.into_iter().map(|v| checked_field(v, "owner"));
            let owners: Vec<&Value> = owners.collect();
            owners.windows(2).filter(|pair| pair[0] != pair[1]).count()
        };
        let changes = history
            .orders(base, later)
            .into_iter()
            .map(changes)
            .min()
            .expect("a history has an order");
        if changes > 1 {
            let least = if lacks_version(observed, s, Bound::Included(observed.opening())) {
                "at least "
            } else {
                ""
            };
            vec![said!(
                s,
                " changes hands ",
                least,
                changes.to_string(),
                " times"
            )]
        } else {
            Vec::new()
        }
    });
    let held = said!("no shard changes hands more than once in the versions the rules read");
    found_or_held(found, held, true, unsure)
}

/// `one_owner_per_tenure` checks the tenures, each a shard, a generation and an attempt counter. A
/// tenure that a version surely after the reference holds has one owner, and two owners of a tenure that
/// only a reference version after the first holds are an unknown. The roles mark's entry counts among a
/// tenure's owners when the roles read precedes the run window's end, also where a restoration ends
/// observation earlier.
///
/// [`Facts::after_ref`] orders each activation against the reference. One surely before it is checked
/// for nothing else and counts toward its key's repeats. Any other has an even epoch of at least 2 and
/// is made by an owner of the tenure at half that epoch. A bad epoch is a finding where the activation is
/// surely after the reference and an unknown where it lies within the clock error. An activation that no
/// version names owner is a finding where it is surely after the reference, observation is uncut and the
/// shard's records file can lack no version from the earlier window's start to the end of observation,
/// and an unknown in every other case.
///
/// Repeats count activations per shard, generation and epoch, an epoch no attempt counter doubles to
/// included. A key activated more than once is a finding where one of its activations is surely after
/// the reference, and an unknown where none is and one lies within the clock error; over a log that can
/// lack an activation the sentence gives the count and the hosts as the least that hold. A package host with
/// no line in `activations.jsonl` is an unknown. The guardrail is met where two hosts share a repeated key
/// one of whose activations is surely after the reference. A `Held` covers the rows the cut retained; the
/// caller grades the coverage of `activations.jsonl` and the records files.
///
/// The sentences of a tenure's owners and of a repeated key's hosts write the names as Python's `repr`
/// writes a sorted list, with one difference: a code point that Unicode 13.0 leaves unassigned stands
/// as itself in a quoted name, where Python 3.9 escapes it.
///
/// # Panics
///
/// When `observed` or `facts` lacks a shard of the roles mark, which a cut and facts from one
/// [`reading`] exclude, or when the evidence is off the layout.
///
/// [`reading`]: super::reading
pub fn one_owner_per_tenure(observed: &Observed<'_>, facts: &Facts) -> RuleResult {
    let p = observed.package();
    let roles = roles(observed.evidence());
    let run_end = checked_field(checked_member(p, "run"), "end");
    // The mark's entry counts where the roles read precedes the run window's end, even where
    // observation ends earlier.
    let read_before_run_end = time(roles) < number(run_end);

    // The owners of each tenure, and whether a version surely after the reference holds it.
    let mut owners: BTreeMap<Tenure<'_>, BTreeSet<&Text>> = BTreeMap::new();
    let mut scored: BTreeMap<Tenure<'_>, bool> = BTreeMap::new();
    for (s, pinned) in checked_object(checked_field(roles, "shards")).iter() {
        let tenure = |v| {
            (
                s,
                count(checked_field(v, "generation")),
                count(checked_field(v, "attempts")),
            )
        };
        let history = facts
            .history_of(s)
            .expect("the facts hold each shard's history");
        for v in history.refs().iter().skip(1) {
            scored.insert(tenure(v), false);
        }
        for v in history.also_after().chain(history.after()) {
            scored.insert(tenure(v), true);
        }
        let pinned = read_before_run_end.then_some(pinned);
        for v in pinned.into_iter().chain(records(observed, s)) {
            let owner = checked_text(checked_field(v, "owner"));
            owners.entry(tenure(v)).or_default().insert(owner);
        }
    }
    let (mut found, mut unsure) = (Vec::new(), Vec::new());
    let mut returned = Vec::new();
    for (tenure, names) in &owners {
        if names.len() < 2 {
            continue;
        }
        let Some(&sure) = scored.get(tenure) else {
            continue;
        };
        let (s, g, a) = tenure;
        let detail = said!(
            s,
            " names owners ",
            sorted(names.iter().map(|name| (*name).clone())),
            " at generation ",
            g,
            " attempts ",
            a
        );
        if sure { &mut found } else { &mut unsure }.push(detail);
    }

    // Each activation, recorded under its shard, generation and epoch for the repeat count before an
    // activation before the reference is skipped.
    let activations = observed
        .file("activations.jsonl")
        .expect("the layout requires the activations");
    let mut made: BTreeMap<Activation<'_>, Vec<(&Text, Option<bool>)>> = BTreeMap::new();
    // A report can show the effect of a stop request for its instance only if the report is read
    // at or after the request.
    let stop = facts.stop().filter(|stop| {
        stop_request(observed.evidence()).is_some_and(|request| time(request) <= number(stop))
    });
    for row in checked_list(activations) {
        let host = checked_text(checked_field(row, "host"));
        for a in checked_list(checked_field(row, "activations")) {
            let (shard, generation) = (
                checked_text(checked_field(a, "shard")),
                count(checked_field(a, "generation")),
            );
            let epoch = count(checked_field(a, "attempt"));
            let now = facts.after_ref(checked_field(a, "time"));
            made.entry((shard, generation, epoch))
                .or_default()
                .push((host, now));
            if let (true, Some(stop)) = (host == facts.target(), stop) {
                let stamp = checked_field(a, "time");
                let detail = said!(
                    host,
                    ", the stopped host, activates ",
                    shard,
                    " at generation ",
                    generation,
                    " epoch ",
                    epoch,
                    " at ",
                    str_of(stamp)
                );
                match later(stamp, stop, facts.error()) {
                    Some(true) => found.push(said!(detail, ", behind its stop")),
                    None => returned.push(said!(detail, ", within the clock error of its stop")),
                    Some(false) => {}
                }
            }
            if now == Some(false) {
                continue;
            }
            let surely = now == Some(true);
            let doubled: u64 = epoch
                .to_string()
                .parse()
                .expect("the schema bounds an epoch");
            if doubled < 2 || doubled % 2 == 1 {
                let detail = said!(
                    host,
                    " activates ",
                    shard,
                    " at generation ",
                    generation,
                    " with epoch ",
                    epoch,
                    ", which no attempt counter doubles to"
                );
                if surely { &mut found } else { &mut unsure }.push(detail);
                continue;
            }
            let attempts = Integer::from(doubled / 2);
            if owners
                .get(&(shard, generation, &attempts))
                .is_some_and(|names| names.contains(host))
            {
                continue;
            }
            let read = !observed.cut()
                && !lacks_version(observed, shard, Bound::Included(observed.opening()));
            let detail = said!(
                host,
                " activates ",
                shard,
                " at generation ",
                generation,
                " epoch ",
                epoch,
                ", but no version names it owner at attempts ",
                attempts
            );
            if surely && read {
                &mut found
            } else {
                &mut unsure
            }
            .push(detail);
        }
    }

    // The keys of shard, generation and epoch activated more than once. A completion only adds
    // activations, so over a gap the count and the hosts are the least that hold.
    let span = (
        Bound::Included(observed.opening()),
        Bound::Excluded(observed.end().clone()),
    );
    let least = if observed.lacks(&Text::from("activations.jsonl"), span) {
        "at least "
    } else {
        ""
    };
    let counted: BTreeMap<&Activation<'_>, BTreeSet<&Text>> = made
        .iter()
        .filter(|(_, m)| m.iter().any(|(_, now)| *now == Some(true)))
        .map(|(key, m)| (key, m.iter().map(|(host, _)| *host).collect()))
        .collect();
    for (&key, hosts) in &counted {
        let times = made[key].len();
        if times > 1 {
            let (s, g, epoch) = key;
            let hosts = sorted(hosts.iter().map(|host| (*host).clone()));
            found.push(said!(
                s,
                " is activated ",
                least,
                times.to_string(),
                " times at generation ",
                g,
                " epoch ",
                epoch,
                ", by ",
                least,
                hosts
            ));
        }
    }
    for (key, m) in &made {
        if m.len() > 1 && !counted.contains_key(key) && m.iter().any(|(_, now)| now.is_none()) {
            let (s, g, epoch) = key;
            let times = m.len().to_string();
            unsure.push(said!(
                s,
                " is activated ",
                times,
                " times at generation ",
                g,
                " epoch ",
                epoch
            ));
        }
    }

    // The package hosts with no line, then the undecided details.
    let lines: BTreeSet<&Text> = checked_list(activations)
        .iter()
        .map(|row| checked_text(checked_field(row, "host")))
        .collect();
    let mut unknown: Vec<Text> = checked_list(checked_member(p, "hosts"))
        .iter()
        .map(checked_text)
        .filter(|host| !lines.contains(host))
        .map(|host| said!("host ", host, " has no activation records"))
        .collect();
    unknown.extend(unsure.into_iter().map(|detail| {
        said!(
            detail,
            ": within the clock error of the reference or past the versions read"
        )
    }));
    unknown.extend(returned);
    let met = counted.values().any(|hosts| hosts.len() > 1);
    let held = said!(
        "each tenure has one owner, and each activation is made once by its owner at twice its \
         attempt counter"
    );
    found_or_held(found, held, met, unknown)
}

#[cfg(test)]
#[path = "version_rules_tests.rs"]
mod tests;
