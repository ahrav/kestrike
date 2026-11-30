//! The binding of the hit gate's judgment to a measurement campaign's hosts and runs: [`hit_gate`]
//! returns H's campaign-level result and the samples digests the judgment admitted, each bound to
//! one run, workload, phase and client instance; [`demote`] adds reasons to such a result.
//!
//! A digest binds only from a run at arm B outside a null block of a decided cell whose every role
//! but `toolchain` and `dependencies` ran on an admitted host, and only where the receipt's
//! `candidate` is the campaign's commit. A digest that two or more runs of the receipt carry binds
//! none.

use std::collections::HashMap;

use super::records::{canonical, evidence_problem};
use super::vocabulary::GATE_PROVENANCE;
use crate::hit_gate::{self, Arm, Counts, Lane, ObligationIds, Position, Refusal, parse, schedule};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Text, text};

/// The gate's judgment, called with the arguments of [`hit_gate::judge`] in its order.
pub(super) type Judge<'j> = dyn Fn(
        &Value,
        &Text,
        &ObligationIds,
        &Value,
        &Lane<'_>,
        Option<&Text>,
        &Text,
    ) -> Result<Value, Refusal>
    + 'j;

struct Host<'h> {
    name: &'h Text,
    members: &'h Object,
    instance: &'h Text,
}

/// Values under text keys in first-insertion order. A key keeps its place when its value is
/// replaced, and a taken value leaves an empty slot.
struct Keyed<V> {
    order: Vec<(Text, Option<V>)>,
    at: HashMap<Text, usize>,
}

impl<V> Keyed<V> {
    fn new() -> Self {
        Self {
            order: Vec::new(),
            at: HashMap::new(),
        }
    }

    fn slot(&mut self, key: &Text) -> &mut Option<V> {
        let at = *self.at.entry(key.clone()).or_insert_with(|| {
            self.order.push((key.clone(), None));
            self.order.len() - 1
        });
        &mut self.order[at].1
    }

    fn take(&mut self, key: &Text) -> Option<V> {
        let at = *self.at.get(key)?;
        self.order[at].1.take()
    }

    fn into_entries(self) -> impl Iterator<Item = (Text, V)> {
        self.order
            .into_iter()
            .filter_map(|(key, value)| Some((key, value?)))
    }
}

fn object_of<'v>(value: &'v Value, what: &Text) -> Result<&'v Object, Refusal> {
    match value {
        Value::Object(members) => Ok(members),
        _ => Err(Refusal::fault(text!(what, " is not an object"))),
    }
}

fn member<'v>(object: &'v Object, key: &str, what: &Text) -> Result<&'v Value, Refusal> {
    object
        .get(key)
        .ok_or_else(|| Refusal::fault(text!(what, " holds no ", key)))
}

fn word(value: &str) -> Value {
    Value::String(Text::from(value))
}

fn inconclusive(reason: Text) -> (Value, Object) {
    let mut result = Object::new();
    result.insert("verdict", word("inconclusive"));
    result.insert("reasons", Value::Array(vec![Value::String(reason)]));
    (Value::Object(result), Object::new())
}

/// `demote` returns a copy of `result` whose `reasons` array holds the items from iterating the
/// original `reasons` member, followed by the argument `reasons`, and whose `verdict` is `handoff`
/// where `result` holds a `handoff` member and `inconclusive` otherwise. The members `reasons` and
/// `verdict` keep their places in `result`; a `verdict` that `result` lacks comes last.
///
/// # Errors
///
/// A fault where `result` is not an object, holds no `reasons`, or holds `reasons` that
/// [`python::iterated`] cannot iterate.
pub fn demote(result: &Value, reasons: &[Text]) -> Result<Value, Refusal> {
    let what = Text::from("the result");
    let members = object_of(result, &what)?;
    let own = python::iterated(member(members, "reasons", &what)?)
        .ok_or_else(|| Refusal::fault(Text::from("the result's reasons are not iterable")))?;
    let mut all = own.into_owned();
    all.extend(reasons.iter().cloned().map(Value::String));
    let verdict = if members.get("handoff").is_some() {
        "handoff"
    } else {
        "inconclusive"
    };
    let mut demoted = members.clone();
    demoted.insert("reasons", Value::Array(all));
    demoted.insert("verdict", word(verdict));
    Ok(Value::Object(demoted))
}

/// `hit_gate` returns the campaign-level result of the hit-latency member [`super::H`] from the
/// hit gate's own judgment of the campaign file `reference` names, and the samples digests that
/// judgment admitted for non-null candidate-arm runs of decided cells, each the key of an object
/// with the fields `run`, `workload`, `phase` and `client`.
///
/// `reference` is the campaign's `hit_gate` member, where `None` and null name no file. `commit` is
/// the campaign's commit, `hosts` the object [`super::admit_hosts`] returns, `document` the
/// manifest, which the judgment checks, and `ids`, `lane` and `judge_sha256` the arguments
/// [`hit_gate::judge`] takes. `document` must satisfy the JSON reader's nesting limit of
/// [`crate::json::MAX_DEPTH`] levels, as [`hit_gate::judge`] requires of it.
///
/// [`evidence_problem`] reads the referenced file once under the name `hit-gate campaign`. A
/// problem of that read, and an absent reference, give an `inconclusive` result with that one
/// reason and no bound run. The judgment takes the campaign [`parse`] reads from those bytes and
/// the reference's `sha256`, which [`evidence_problem`] found equal to their SHA-256. The result
/// holds the receipt's `verdict`, empty `reasons`, `receipt_sha256` of the whole receipt by
/// [`canonical`], `gate` with each name of [`GATE_PROVENANCE`] (null where the receipt lacks it)
/// and each cell's `verdict` and `reasons`, and the receipt's `handoff` where it holds one. Where
/// the binding finds reasons, [`demote`] appends them and sets `verdict`.
///
/// # Errors
///
/// The read's fault, the refusal or fault of [`parse`] and of the judgment, and the refusals of a
/// decided cell with no runs and of a cell whose runs differ in count from its schedule. A fault
/// where the receipt, the manifest or `hosts` lacks a member the binding reads or holds it in
/// another type, among them: no client role among the interface's roles, a role's cases that are
/// no list, a seed that is no integer, a protocol count that is no integer from 0 to 2³² − 1, a
/// share that [`python::int`] refuses, a cell key with fewer than two `/` or a lone surrogate, a
/// samples digest that is no text, a role's instance that is a list or an object, and a host
/// whose instance is no text.
#[allow(clippy::too_many_arguments)]
pub fn hit_gate(
    reference: Option<&Value>,
    commit: &Value,
    hosts: &Object,
    document: &Value,
    manifest_sha256: &Text,
    ids: &ObligationIds,
    lane: &Lane<'_>,
    judge_sha256: &Text,
) -> Result<(Value, Object), Refusal> {
    hit_gate_by(
        reference,
        commit,
        hosts,
        document,
        manifest_sha256,
        ids,
        lane,
        judge_sha256,
        &hit_gate::judge,
    )
}

/// `hit_gate_by` is [`hit_gate`] with the gate's judgment taken as `judge`.
#[allow(clippy::too_many_arguments)]
pub(super) fn hit_gate_by(
    reference: Option<&Value>,
    commit: &Value,
    hosts: &Object,
    document: &Value,
    manifest_sha256: &Text,
    ids: &ObligationIds,
    lane: &Lane<'_>,
    judge_sha256: &Text,
    judge: &Judge<'_>,
) -> Result<(Value, Object), Refusal> {
    let reference = match reference {
        None | Some(Value::Null) => {
            return Ok(inconclusive(Text::from(
                "the campaign names no hit-gate campaign",
            )));
        }
        Some(reference) => reference,
    };
    let what = Text::from("hit-gate campaign");
    let data = match evidence_problem(reference, &what)? {
        Ok(data) => data,
        Err(problem) => return Ok(inconclusive(problem)),
    };
    let campaign = parse(&data, &what)?;
    let sha256 = match reference {
        Value::Object(named) => named.get("sha256"),
        _ => None,
    };
    let Some(Value::String(sha256)) = sha256 else {
        return Err(Refusal::fault(Text::from(
            "the hit-gate campaign's reference holds no sha256 text",
        )));
    };
    let receipt = judge(
        document,
        manifest_sha256,
        ids,
        &campaign,
        lane,
        Some(sha256),
        judge_sha256,
    )?;
    let members = object_of(&receipt, &Text::from("the hit gate's receipt"))?;
    let result = summary(&receipt, members)?;
    let receipt = members;
    let candidate = receipt.get("candidate").unwrap_or(&Value::Null);
    if !python::equal(candidate, commit) {
        let reason = Text::from("the hit gate judged another candidate than the commit");
        return Ok((demote(&result, &[reason])?, Object::new()));
    }
    let (q, client) = client_role(document)?;
    let hosts = placed(hosts)?;
    let (reasons, bound) = bind(receipt, q, client, &hosts)?;
    let result = if reasons.is_empty() {
        result
    } else {
        demote(&result, &reasons)?
    };
    Ok((result, bound))
}

fn summary(receipt: &Value, members: &Object) -> Result<Value, Refusal> {
    let what = Text::from("the hit gate's receipt");
    let verdict = member(members, "verdict", &what)?.clone();
    let sha256 = canonical(receipt);
    let mut gate = Object::new();
    for name in GATE_PROVENANCE {
        gate.insert(name, members.get(name).cloned().unwrap_or(Value::Null));
    }
    let mut cells = Object::new();
    for (key, cell) in cells_of(members)?.iter() {
        let what = text!("hit-gate cell ", key);
        let cell = object_of(cell, &what)?;
        let mut entry = Object::new();
        entry.insert("verdict", member(cell, "verdict", &what)?.clone());
        entry.insert("reasons", member(cell, "reasons", &what)?.clone());
        cells.insert(key.clone(), Value::Object(entry));
    }
    gate.insert("cells", Value::Object(cells));
    let mut result = Object::new();
    result.insert("verdict", verdict);
    result.insert("reasons", Value::Array(Vec::new()));
    result.insert("receipt_sha256", Value::String(Text::from(sha256)));
    result.insert("gate", Value::Object(gate));
    if let Some(handoff) = members.get("handoff") {
        result.insert("handoff", handoff.clone());
    }
    Ok(Value::Object(result))
}

fn cells_of(receipt: &Object) -> Result<&Object, Refusal> {
    let cells = member(receipt, "cells", &Text::from("the hit gate's receipt"))?;
    object_of(cells, &Text::from("the hit gate's receipt's cells"))
}

fn client_role(document: &Value) -> Result<(&Object, &Text), Refusal> {
    let manifest = object_of(document, &Text::from("the manifest"))?;
    let qualification = Text::from("the qualification");
    let q = member(manifest, "qualification", &Text::from("the manifest"))?;
    let q = object_of(q, &qualification)?;
    let interface = object_of(
        member(q, "interface", &qualification)?,
        &Text::from("the qualification's interface"),
    )?;
    let roles = object_of(
        member(
            interface,
            "roles",
            &Text::from("the qualification's interface"),
        )?,
        &Text::from("the interface's roles"),
    )?;
    for (role, cases) in roles.iter() {
        let cell = member(q, "cell", &qualification)?;
        let Value::Array(cases) = cases else {
            return Err(Refusal::fault(text!(
                "the cases of role ",
                role,
                " are not a list"
            )));
        };
        if cases.iter().any(|case| python::same(case, cell)) {
            return Ok((q, role));
        }
    }
    Err(Refusal::fault(Text::from(
        "no role of the qualification's interface holds its cell",
    )))
}

fn placed(hosts: &Object) -> Result<Vec<Host<'_>>, Refusal> {
    hosts
        .iter()
        .map(|(name, host)| {
            let what = text!("host ", name);
            let members = object_of(host, &what)?;
            match member(members, "instance", &what)? {
                Value::String(instance) => Ok(Host {
                    name,
                    members,
                    instance,
                }),
                _ => Err(Refusal::fault(text!(what, "'s instance is no text"))),
            }
        })
        .collect()
}

fn bind(
    receipt: &Object,
    q: &Object,
    client: &Text,
    hosts: &[Host<'_>],
) -> Result<(Vec<Text>, Object), Refusal> {
    let mut reasons = Vec::new();
    let mut bound: Keyed<Value> = Keyed::new();
    let mut carriers: Keyed<Vec<Text>> = Keyed::new();
    for (key, cell) in cells_of(receipt)?.iter() {
        let what = text!("hit-gate cell ", key);
        let cell = object_of(cell, &what)?;
        let verdict = member(cell, "verdict", &what)?;
        let decided = matches!(verdict, Value::String(v) if *v == "pass" || *v == "fail");
        let runs = match cell.get("runs") {
            Some(runs) if python::truthy(runs) => runs,
            _ if decided => {
                return Err(Refusal::refused(text!(
                    "hit-gate cell ",
                    key,
                    " reads ",
                    python::str_of(verdict),
                    " with no admitted runs or identity"
                )));
            }
            _ => continue,
        };
        let runs = carried(key, runs, &mut carriers)?;
        let identity = object_of(
            member(cell, "identity", &what)?,
            &text!("the identity of ", what),
        )?;
        let admitted = held(key, identity, client, hosts, &mut reasons)?;
        if !decided {
            continue;
        }
        let [workload, phase, share] = parts(key)?;
        let plan = positions(receipt, q, key, [&workload, &phase, &share])?;
        if plan.len() != runs.len() {
            return Err(Refusal::refused(text!(
                "hit-gate cell ",
                key,
                " admitted ",
                runs.len(),
                " runs, not its schedule's ",
                plan.len()
            )));
        }
        if !admitted {
            continue;
        }
        let instance = match identity.get_text(client) {
            Some(Value::Object(role)) => role.get("instance"),
            _ => None,
        };
        for (position, (digest, id)) in plan.iter().zip(&runs) {
            if position.arm != Arm::B || position.null {
                continue;
            }
            let instance = instance.ok_or_else(|| {
                Refusal::fault(text!(
                    what,
                    " holds no instance of its client role ",
                    client
                ))
            })?;
            let mut entry = Object::new();
            entry.insert("run", (*id).clone());
            entry.insert("workload", Value::String(workload.clone()));
            entry.insert("phase", Value::String(phase.clone()));
            entry.insert("client", instance.clone());
            *bound.slot(digest) = Some(Value::Object(entry));
        }
    }
    let bound = unshared(carriers, bound, &mut reasons);
    Ok((reasons, bound))
}

fn unshared(
    carriers: Keyed<Vec<Text>>,
    mut bound: Keyed<Value>,
    reasons: &mut Vec<Text>,
) -> Object {
    for (digest, mut runs) in carriers.into_entries() {
        if runs.len() > 1 && bound.take(&digest).is_some() {
            runs.sort();
            reasons.push(text!(
                "hit-gate runs ",
                Text::join(" and ", runs.iter()),
                " carry the same samples ",
                digest,
                ", so those samples bind no cell"
            ));
        }
    }
    let mut out = Object::new();
    for (digest, entry) in bound.into_entries() {
        out.insert(digest, entry);
    }
    out
}

fn carried<'r>(
    key: &Text,
    runs: &'r Value,
    carriers: &mut Keyed<Vec<Text>>,
) -> Result<Vec<(&'r Text, &'r Value)>, Refusal> {
    let Value::Array(runs) = runs else {
        return Err(Refusal::fault(text!(
            "the runs of hit-gate cell ",
            key,
            " are not a list"
        )));
    };
    let what = text!("a run of hit-gate cell ", key);
    runs.iter()
        .map(|run| {
            let run = object_of(run, &what)?;
            let Value::String(digest) = member(run, "samples_sha256", &what)? else {
                return Err(Refusal::fault(text!(
                    what,
                    " holds a samples_sha256 that is no text"
                )));
            };
            let id = member(run, "id", &what)?;
            carriers
                .slot(digest)
                .get_or_insert_with(Vec::new)
                .push(text!(key, " ", python::str_of(id)));
            Ok((digest, id))
        })
        .collect()
}

fn held(
    key: &Text,
    identity: &Object,
    client: &Text,
    hosts: &[Host<'_>],
    reasons: &mut Vec<Text>,
) -> Result<bool, Refusal> {
    let mut admitted = true;
    for (role, value) in identity.iter() {
        if *role == "toolchain" || *role == "dependencies" {
            continue;
        }
        let what = text!("role ", role, " of hit-gate cell ", key);
        let instance = member(object_of(value, &what)?, "instance", &what)?;
        let found = match instance {
            // For a shared instance, the last host gives the admission, name and clock.
            Value::String(instance) => hosts.iter().rev().find(|host| host.instance == instance),
            Value::Array(_) | Value::Object(_) => {
                return Err(Refusal::fault(text!(
                    what,
                    " names an instance that is no key"
                )));
            }
            _ => None,
        };
        let host = match found {
            Some(host) => {
                let admission = member(host.members, "admitted", &text!("host ", host.name))?;
                python::truthy(admission).then_some(host)
            }
            None => None,
        };
        match host {
            None => {
                admitted = false;
                reasons.push(text!(
                    "hit-gate cell ",
                    key,
                    " role ",
                    role,
                    " ran on instance ",
                    python::str_of(instance),
                    ", which no admitted campaign host names"
                ));
            }
            Some(host) if role == client => {
                let clock = member(host.members, "clock", &text!("host ", host.name))?;
                if !python::equal(clock, &word("trusted")) {
                    reasons.push(text!(
                        "hit-gate cell ",
                        key,
                        "'s client host ",
                        host.name,
                        " has an untrusted clock"
                    ));
                }
            }
            Some(_) => {}
        }
    }
    Ok(admitted)
}

fn parts(key: &Text) -> Result<[Text; 3], Refusal> {
    let slashes = key
        .code_points()
        .filter(|&code| code == u32::from(b'/'))
        .count();
    if slashes < 2 {
        return Err(Refusal::fault(text!(
            "hit-gate cell ",
            key,
            " holds fewer than two / in its key"
        )));
    }
    let (rest, share) = key.rpartition(b'/');
    let (workload, phase) = rest.rpartition(b'/');
    Ok([workload, phase, share])
}

fn positions(
    receipt: &Object,
    q: &Object,
    key: &Text,
    [workload, phase, share]: [&Text; 3],
) -> Result<Vec<Position>, Refusal> {
    let Value::Integer(seed) = member(receipt, "seed", &Text::from("the hit gate's receipt"))?
    else {
        return Err(Refusal::fault(Text::from(
            "the hit gate's receipt holds a seed that is no integer",
        )));
    };
    let share = python::int(&Value::String(share.clone()))
        .map_err(|_| Refusal::fault(text!("the share of hit-gate cell ", key, " is no integer")))?;
    let counts = counts(q)?;
    schedule(&text!(seed), [workload, phase, &text!(share)], counts)
        .ok_or_else(|| Refusal::fault(text!("hit-gate cell ", key, " holds a lone surrogate")))
}

fn counts(q: &Object) -> Result<Counts, Refusal> {
    let what = Text::from("the qualification's protocol");
    let protocol = member(q, "protocol", &Text::from("the qualification"))?;
    let protocol = object_of(protocol, &what)?;
    let count = |key: &str| -> Result<u32, Refusal> {
        match member(protocol, key, &what)? {
            Value::Integer(count) => count.to_string().parse().ok(),
            _ => None,
        }
        .ok_or_else(|| {
            Refusal::fault(text!(
                what,
                "'s ",
                key,
                " is no integer from 0 to 4294967295"
            ))
        })
    };
    Ok(Counts {
        null_blocks: count("null_blocks")?,
        blocks: count("blocks")?,
        repeats: count("repeats")?,
    })
}

#[cfg(test)]
#[path = "binding_tests.rs"]
pub(crate) mod tests;
