//! GD-2 rules evaluate shard versions and host activations. Each takes the evidence cut at the end
//! of observation and the facts from [`reading`]. Each rule evaluates only rows retained by the cut.
//! A finding outranks an unknown, as [`found_or_held`] decides.
//!
//! Details use Python's `str` for numbers and Python's `repr` for versions, in their lines' member
//! order, and for lists of names.
//!
//! [`reading`]: super::reading

use std::collections::{BTreeMap, BTreeSet};

use super::facts::{Facts, Observed, Word, found_or_held, placed};
use super::package::number;
use super::refusal::said;
use super::schema::{
    checked_field, checked_list, checked_member, checked_object, checked_text, sorted,
};
use crate::json::{Integer, Value};
use crate::python::{repr, str_of};
use crate::text::Text;

pub type Verdict = (Word, Vec<Text>, bool);

type Tenure = (Text, Integer, Integer);

fn roles<'v>(observed: &'v Observed<'_>) -> &'v Value {
    observed
        .file("injection/roles.json")
        .expect("the layout requires the roles")
}

fn role<'v>(roles: &'v Value, shard: &Text) -> &'v Value {
    let shard = shard.to_str().expect("a shard's name is ASCII");
    checked_field(checked_field(roles, "shards"), shard)
}

fn records<'v>(observed: &'v Observed<'_>, shard: &Text) -> &'v [Value] {
    let rel = said!("records/", shard, ".jsonl");
    let rel = rel.to_str().expect("a shard's name is ASCII");
    checked_list(
        observed
            .file(rel)
            .expect("the layout requires each shard's records"),
    )
}

fn count(value: &Value) -> &Integer {
    match value {
        Value::Integer(integer) => integer,
        other => panic!("the schema made {other:?} a count"),
    }
}

fn field<'v>(v: &'v Value, key: &str) -> &'v Value {
    checked_field(v, key)
}

pub fn takeover(observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let roles = roles(observed);
    let mut wrong = Vec::new();
    for s in facts.owned() {
        let before = role(roles, s);
        let pinned = (field(before, "generation"), field(before, "volume"));
        let last = records(observed, s).last();
        let ends = last.is_some_and(|v| {
            field(v, "owner") == field(before, "standby")
                && (field(v, "generation"), field(v, "volume")) == pinned
        });
        if !observed.restored() && !ends {
            wrong.push(said!(
                s,
                " ends the run window as ",
                str_of(last.unwrap_or(&Value::Null)),
                ", not owned by ",
                str_of(field(before, "standby")),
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
            if (field(v, "generation"), field(v, "volume")) != pinned {
                wrong.push(said!(
                    s,
                    " names generation ",
                    str_of(field(v, "generation")),
                    " and volume ",
                    str_of(field(v, "volume")),
                    " at ",
                    str_of(field(v, "time")),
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

pub fn others_keep_owner(_observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let target = Value::String(facts.target().clone());
    let mut changed = Vec::new();
    for (s, history) in facts.history() {
        let refs = history.refs();
        if refs.iter().any(|r| *field(r, "owner") == target) {
            continue;
        }
        let roleless = refs.iter().all(|r| *field(r, "standby") != target);
        let owner = field(refs.last().expect("a history holds a reference"), "owner");
        for v in history.after() {
            if field(v, "owner") != owner {
                let detail = said!(
                    s,
                    " names owner ",
                    str_of(field(v, "owner")),
                    " at ",
                    str_of(field(v, "time")),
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

pub fn no_generation_change(_observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let (found, unsure) = placed(facts, |s, base, later| {
        let generation = field(base, "generation");
        later
            .iter()
            .filter(|v| field(v, "generation") != generation)
            .map(|v| {
                said!(
                    s,
                    " reads generation ",
                    str_of(field(v, "generation")),
                    " at ",
                    str_of(field(v, "time")),
                    ", not ",
                    str_of(generation)
                )
            })
            .collect()
    });
    let held = said!("no shard's generation changes after its reference version");
    found_or_held(found, held, true, unsure)
}

pub fn changes_hands_once(_observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let (found, unsure) = placed(facts, |s, base, later| {
        let owners: Vec<&Value> = std::iter::once(base)
            .chain(later)
            .map(|v| field(v, "owner"))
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

pub fn one_owner_per_tenure(observed: &Observed<'_>, facts: &Facts) -> Verdict {
    let p = observed.package();
    let roles = roles(observed);
    let end = checked_field(checked_member(p, "run"), "end");
    let pinned_read = number(field(roles, "time")) < number(end);
    let mut owners: BTreeMap<Tenure, BTreeSet<Text>> = BTreeMap::new();
    let mut scored: BTreeMap<Tenure, bool> = BTreeMap::new();
    for (s, pinned) in checked_object(field(roles, "shards")).iter() {
        let tenure = |v: &Value| {
            let generation = count(field(v, "generation")).clone();
            (s.clone(), generation, count(field(v, "attempts")).clone())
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
        let pinned = pinned_read.then_some(pinned);
        for v in pinned.into_iter().chain(records(observed, s)) {
            let owner = checked_text(field(v, "owner")).clone();
            owners.entry(tenure(v)).or_default().insert(owner);
        }
    }
    let (mut found, mut unsure) = (Vec::new(), Vec::new());
    for (tenure, names) in &owners {
        let Some(&sure) = scored.get(tenure).filter(|_| names.len() > 1) else {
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
    let activations = observed
        .file("activations.jsonl")
        .expect("the layout requires the activations");
    let mut made: BTreeMap<Tenure, Vec<(Text, Option<bool>)>> = BTreeMap::new();
    for row in checked_list(activations) {
        let host = checked_text(field(row, "host"));
        for a in checked_list(field(row, "activations")) {
            let (shard, generation) = (
                checked_text(field(a, "shard")),
                count(field(a, "generation")),
            );
            let epoch = count(field(a, "attempt"));
            let now = facts.after_ref(field(a, "time"));
            let key = (shard.clone(), generation.clone(), epoch.clone());
            made.entry(key).or_default().push((host.clone(), now));
            if now == Some(false) {
                continue;
            }
            let surely = now == Some(true);
            let twice: u64 = epoch
                .to_string()
                .parse()
                .expect("the schema bounds an epoch");
            if twice < 2 || twice % 2 == 1 {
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
            let attempts = Integer::from(twice / 2);
            let tenure = (shard.clone(), generation.clone(), attempts.clone());
            if owners
                .get(&tenure)
                .is_some_and(|names| names.contains(host))
            {
                continue;
            }
            let rel = said!("records/", shard, ".jsonl");
            let read = !observed.cut() && observed.short().get_text(&rel).is_none();
            let before_end = number(field(a, "time")) < *observed.end();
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
            if surely && read && before_end {
                &mut found
            } else {
                &mut unsure
            }
            .push(detail);
        }
    }
    let counted: BTreeMap<&Tenure, BTreeSet<&Text>> = made
        .iter()
        .filter(|(_, m)| m.iter().any(|(_, now)| *now == Some(true)))
        .map(|(tenure, m)| (tenure, m.iter().map(|(host, _)| host).collect()))
        .collect();
    for (&tenure, hosts) in &counted {
        let times = made[tenure].len();
        if times > 1 {
            let (s, g, a) = tenure;
            let hosts = sorted(hosts.iter().map(|host| (*host).clone()));
            found.push(said!(
                s,
                " is activated ",
                times.to_string(),
                " times at generation ",
                g,
                " epoch ",
                a,
                ", by ",
                hosts
            ));
        }
    }
    for (tenure, m) in &made {
        if m.len() > 1 && !counted.contains_key(tenure) && m.iter().any(|(_, now)| now.is_none()) {
            let (s, g, a) = tenure;
            let times = m.len().to_string();
            unsure.push(said!(
                s,
                " is activated ",
                times,
                " times at generation ",
                g,
                " epoch ",
                a
            ));
        }
    }
    let lines: BTreeSet<&Text> = checked_list(activations)
        .iter()
        .map(|row| checked_text(field(row, "host")))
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
