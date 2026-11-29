//! GD-2 rules evaluate shard versions and host activations. Each takes the evidence cut at the end
//! of observation and the facts from [`reading`]. Each rule evaluates only rows retained by the cut.
//! A finding outranks an unknown, as [`found_or_held`] decides. Each rule returns a [`Verdict`] and refuses
//! nothing; its word covers only the rows it is handed. The reach and the coverage of the files a rule
//! reads are the caller's to grade, so a rule's `Held` alone does not show that the evidence it needs was
//! collected.
//!
//! Details use Python's `str` for numbers and Python's `repr` for versions, in their lines' member
//! order, and for lists of names.
//!
//! [`reading`]: super::reading

use std::collections::{BTreeMap, BTreeSet};

use super::facts::{Facts, Observed, Verdict, found_or_held, placed, records};
use super::package::number;
use super::refusal::said;
use super::schema::{
    checked_field, checked_list, checked_member, checked_object, checked_text, sorted,
};
use crate::json::{Integer, Value};
use crate::python::{repr, str_of};
use crate::text::Text;

type Tenure = (Text, Integer, Integer);

type Activation = (Text, Integer, Integer);

fn roles<'v>(observed: &'v Observed<'_>) -> &'v Value {
    observed
        .file("injection/roles.json")
        .expect("the layout requires the roles")
}

fn role<'v>(roles: &'v Value, shard: &Text) -> &'v Value {
    let shard = shard.to_str().expect("a shard's name is ASCII");
    checked_field(checked_field(roles, "shards"), shard)
}

fn records_rel(shard: &Text) -> Text {
    said!("records/", shard, ".jsonl")
}

fn count(value: &Value) -> &Integer {
    match value {
        Value::Integer(integer) => integer,
        other => panic!("the schema made {other:?} a count"),
    }
}

/// `takeover` checks each shard the target owned at the roles read. Where `restored` is unset, the
/// shard's last cut version must be owned by the roles mark's standby at the mark's generation and volume;
/// where it is set, the last version goes unread. Each version from the shard's takeover write on must
/// name the mark's generation and volume. The guardrail is never met.
///
/// # Panics
///
/// When `facts` holds no takeover write for a shard it names owned, which [`reading`] gives for each,
/// or when the evidence is off the layout.
///
/// [`reading`]: super::reading
pub fn takeover(observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let roles = roles(observed);
    let mut wrong = Vec::new();
    for s in facts.owned() {
        let before = role(roles, s);
        let pinned = (
            checked_field(before, "generation"),
            checked_field(before, "volume"),
        );
        let last = records(observed, s).last();
        let ends = |v: &Value| {
            checked_field(v, "owner") == checked_field(before, "standby")
                && (checked_field(v, "generation"), checked_field(v, "volume")) == pinned
        };
        if !observed.restored() && !last.is_some_and(ends) {
            wrong.push(said!(
                s,
                " ends the run window as ",
                str_of(last.unwrap_or(&Value::Null)),
                ", not owned by ",
                str_of(checked_field(before, "standby")),
                " at generation ",
                str_of(pinned.0),
                " and volume ",
                str_of(pinned.1)
            ));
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
    found_or_held(wrong, held, false, Vec::new())
}

/// `others_keep_owner` checks each shard the target owns in none of its reference versions: each later
/// version names the owner of the last reference version. A shard has several reference versions only
/// under a roles read at or after the stop; an owner change among them reads neither a finding nor an
/// unknown, since the later versions compare with the last reference alone. The guardrail is met where a
/// changed shard names the target as standby in none of its reference versions.
pub fn others_keep_owner(_observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let target = Value::String(facts.target().clone());
    let mut changed = Vec::new();
    for (s, history) in facts.history() {
        let refs = history.refs();
        if refs.iter().any(|r| *checked_field(r, "owner") == target) {
            continue;
        }
        let roleless = refs.iter().all(|r| *checked_field(r, "standby") != target);
        let owner = checked_field(refs.last().expect("a history holds a reference"), "owner");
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
        }
    }
    let met = changed.iter().any(|(roleless, _)| *roleless);
    let found = changed.into_iter().map(|(_, detail)| detail).collect();
    let held = said!("every shard the target did not own keeps its owner");
    found_or_held(found, held, met, Vec::new())
}

/// `no_generation_change` checks that each version [`placed`] gives after a shard's reference version
/// names the reference's generation; its unknowns are those [`placed`] gives. Any finding meets the
/// guardrail.
pub fn no_generation_change(_observed: &Observed<'_>, facts: &Facts) -> Verdict {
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
pub fn changes_hands_once(_observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let (found, unsure) = placed(facts, |s, base, later| {
        let owners: Vec<&Value> = std::iter::once(base)
            .chain(later)
            .map(|v| checked_field(v, "owner"))
            .collect();
        let changes = owners.windows(2).filter(|pair| pair[0] != pair[1]).count();
        if changes > 1 {
            vec![said!(s, " changes hands ", changes.to_string(), " times")]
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
/// observation earlier. Each activation after the reference has an even epoch of at least 2, made by an
/// owner of the tenure at half that epoch. An activation that no version names owner is a finding only
/// where observation is uncut, the shard's records file is collected to the end and the activation
/// precedes the end of observation; otherwise it is an unknown. A tenure activated more than once, one
/// activation surely after the reference, is a finding; a package host with no line in
/// `activations.jsonl` is an unknown. The guardrail is met where two hosts activate one tenure and one
/// activation is surely after the reference.
///
/// # Panics
///
/// When `facts` holds no history for a shard of the roles mark, which [`reading`] gives for each, or
/// when the evidence is off the layout.
///
/// [`reading`]: super::reading
pub fn one_owner_per_tenure(observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let p = observed.package();
    let roles = roles(observed);
    let run_end = checked_field(checked_member(p, "run"), "end");
    // The mark's entry counts where the roles read precedes the run window's end, even where
    // observation ends earlier.
    let read_before_run_end = number(checked_field(roles, "time")) < number(run_end);

    // The owners of each tenure, and whether a version surely after the reference holds it.
    let mut owners: BTreeMap<Tenure, BTreeSet<Text>> = BTreeMap::new();
    let mut scored: BTreeMap<Tenure, bool> = BTreeMap::new();
    for (s, pinned) in checked_object(checked_field(roles, "shards")).iter() {
        let tenure = |v: &Value| {
            let generation = count(checked_field(v, "generation")).clone();
            (
                s.clone(),
                generation,
                count(checked_field(v, "attempts")).clone(),
            )
        };
        let history = facts
            .history_of(s)
            .expect("the facts hold each shard's history");
        for v in history.refs().iter().skip(1) {
            scored.insert(tenure(v), false);
        }
        for v in history.after() {
            scored.insert(tenure(v), true);
        }
        let pinned = read_before_run_end.then_some(pinned);
        for v in pinned.into_iter().chain(records(observed, s)) {
            let owner = checked_text(checked_field(v, "owner")).clone();
            owners.entry(tenure(v)).or_default().insert(owner);
        }
    }
    let (mut found, mut unsure) = (Vec::new(), Vec::new());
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
            sorted(names.iter().cloned()),
            " at generation ",
            g,
            " attempts ",
            a
        );
        if sure { &mut found } else { &mut unsure }.push(detail);
    }

    // Each activation, recorded for the repeat count before an activation before the reference is
    // skipped.
    let activations = observed
        .file("activations.jsonl")
        .expect("the layout requires the activations");
    let mut made: BTreeMap<Activation, Vec<(&Text, Option<bool>)>> = BTreeMap::new();
    for row in checked_list(activations) {
        let host = checked_text(checked_field(row, "host"));
        for a in checked_list(checked_field(row, "activations")) {
            let (shard, generation) = (
                checked_text(checked_field(a, "shard")),
                count(checked_field(a, "generation")),
            );
            let epoch = count(checked_field(a, "attempt"));
            let now = facts.after_ref(checked_field(a, "time"));
            let key = (shard.clone(), generation.clone(), epoch.clone());
            made.entry(key).or_default().push((host, now));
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
            let tenure = (shard.clone(), generation.clone(), attempts.clone());
            if owners
                .get(&tenure)
                .is_some_and(|names| names.contains(host))
            {
                continue;
            }
            let read = !observed.cut() && observed.short().get_text(&records_rel(shard)).is_none();
            let before_observation_end = number(checked_field(a, "time")) < *observed.end();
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
            if surely && read && before_observation_end {
                &mut found
            } else {
                &mut unsure
            }
            .push(detail);
        }
    }

    // The tenures activated more than once.
    let counted: BTreeMap<&Activation, BTreeSet<&Text>> = made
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
                times.to_string(),
                " times at generation ",
                g,
                " epoch ",
                epoch,
                ", by ",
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
