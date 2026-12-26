//! The binding of the hit gate's judgment to a measurement campaign's hosts and runs:
//! [`hit_gate()`] returns H's campaign-level result and the samples digests the judgment admitted,
//! each bound to one run, workload, phase and client instance; [`demote`] adds reasons to such a
//! result.
//!
//! A digest binds only from a run at arm B outside a null block of a decided cell whose every role
//! ran on an admitted host, and only where the receipt's
//! `candidate` is the campaign's commit. A digest that two or more runs of the receipt carry binds
//! none. The members `toolchain` and `dependencies` of a cell's identity are the gate's own records,
//! every other member is a role, and `client_role` refuses an interface role of either name.

use std::collections::HashMap;

use super::records::{canonical, evidence_problem};
use super::vocabulary::GATE_PROVENANCE;
use crate::hit_gate::{
    self, Arm, Counts, Lane, ObligationIds, Position, Refusal, parse_unique, schedule,
};
use crate::json::{Object, Value};
use crate::python;
use crate::text::{Piece, Text, text};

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

/// One samples digest, the cell key and the id of each run that carries it, and its binding.
struct Carried<'r> {
    digest: &'r Text,
    runs: Vec<(&'r Text, &'r Value)>,
    bound: Option<Value>,
}

/// `seen` holds each digest once, in the order of its first carrying run, and `at` gives each
/// digest's place in `seen`.
#[derive(Default)]
struct Digests<'r> {
    seen: Vec<Carried<'r>>,
    at: HashMap<&'r Text, usize>,
}

impl<'r> Digests<'r> {
    /// `carry` adds the run `id` of the cell `key` to the runs that carry `digest` and returns the
    /// digest's place in `seen`.
    fn carry(&mut self, digest: &'r Text, key: &'r Text, id: &'r Value) -> usize {
        let place = *self.at.entry(digest).or_insert_with(|| {
            self.seen.push(Carried {
                digest,
                runs: Vec::new(),
                bound: None,
            });
            self.seen.len() - 1
        });
        self.seen[place].runs.push((key, id));
        place
    }
}

/// A receipt cell whose `verdict` and `reasons` the summary has read.
struct Cell<'r> {
    key: &'r Text,
    members: &'r Object,
    verdict: &'r Value,
}

fn not_object(what: impl Piece) -> Refusal {
    Refusal::fault(text!(what, " is not an object"))
}

fn absent(what: impl Piece, key: &str) -> Refusal {
    Refusal::fault(text!(what, " holds no ", key))
}

fn object_of(value: &Value, what: impl Piece) -> Result<&Object, Refusal> {
    match value {
        Value::Object(members) => Ok(members),
        _ => Err(not_object(what)),
    }
}

fn member<'v>(object: &'v Object, key: &str, what: impl Piece) -> Result<&'v Value, Refusal> {
    object.get(key).ok_or_else(|| absent(what, key))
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
    let what = "the result";
    let members = object_of(result, what)?;
    let own = python::iterated(member(members, "reasons", what)?)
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
/// manifest, which the judgment checks, `manifest_sha256` the SHA-256 of the manifest's bytes, which
/// the judgment takes as its digest, and `ids`, `lane` and `judge_sha256` the arguments
/// [`hit_gate::judge`] takes. `document` must satisfy the JSON reader's nesting limit of
/// [`crate::json::MAX_DEPTH`] levels, as [`hit_gate::judge`] requires of it.
///
/// [`evidence_problem`] reads the referenced file once under the name `hit-gate campaign`. A
/// problem of that read, and an absent reference, give an `inconclusive` result with that one
/// reason and no bound run. The judgment takes the campaign [`parse_unique`] reads from those bytes and
/// the reference's `sha256`, which [`evidence_problem`] found equal to their SHA-256. The result
/// holds the receipt's `verdict`, empty `reasons`, `receipt_sha256` of the whole receipt by
/// [`canonical`], `gate` with each name of [`GATE_PROVENANCE`] (null where the receipt lacks it)
/// and each cell's `verdict` and `reasons`, and the receipt's `handoff` where it holds one. Where
/// the binding finds reasons, [`demote`] appends them and sets `verdict`.
/// [`parse_unique`] refuses a campaign file nested past [`crate::json::MAX_DEPTH`] levels or holding an
/// integer of more than 4,300 digits (`json::MAX_INTEGER_DIGITS`).
///
/// Read problems report the campaign path using [`Text::repr`], which preserves code points
/// unassigned in Unicode 13.0.
///
/// The binding takes the receipt's order on trust and checks only the count of a decided cell's
/// runs against its schedule: a cell key is `workload/phase/share`, a decided cell lists its runs in
/// the order [`hit_gate::schedule`] gives under the receipt's `seed`, the key's workload, phase and
/// integer share and the protocol's `null_blocks`, `blocks` and `repeats`, one `identity` holds for
/// every run of a cell, and arm B of a non-null block runs the candidate. The client role is the
/// first role of the qualification's `interface.roles`, in document order, whose cases hold its
/// `cell`.
///
/// A receipt of another candidate binds no run and adds its reason. A cell with a role on an
/// instance that no admitted host names binds none of its runs and adds a reason for that role.
/// Where two or more hosts of `hosts` hold one instance, the last of them gives that instance's
/// admission, name and clock. A digest that two or more runs of the receipt carry binds none, and
/// adds its reason only where a run would bind it. The binding checks each role of a cell with
/// runs, which is each member of the cell's identity outside [`hit_gate::RECORDS`], and adds a
/// reason where the client role among them ran on an admitted host whose clock differs from
/// `trusted`.
///
/// # Errors
///
/// `hit_gate` propagates the read's faults, including a failure to close the campaign file, and
/// any refusal or fault from [`parse_unique`] or the judgment. It refuses a decided cell with no runs or
/// one whose run count differs from its schedule, and an interface role named `toolchain` or
/// `dependencies`. `hit_gate` propagates a fault
/// where the receipt, the manifest or `hosts` lacks a member the binding reads, and where a member
/// the binding reads as an object, a list, a text or an integer holds another type. Among these
/// faults: no client role among the interface's roles, a role's cases that are no list, a samples
/// digest that is no text, a role's instance that is a list or an object, and a host whose
/// instance is no text. When a decided cell reaches its schedule, the binding faults on a
/// non-integer seed, a protocol count that is no integer from 0 to 2³² − 1, a share that
/// [`python::int`] refuses, and a cell key with fewer than two `/` or a lone surrogate. The
/// binding reads a host's `admitted` by its truth and a client host's `clock` by its equality
/// with `trusted`, each in any type, and takes a cell's falsy `runs` of any type as no runs.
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

/// `hit_gate_by` is [`hit_gate()`] with the gate's judgment as its last argument: it calls `judge`
/// once after the evidence read succeeds, [`parse_unique`] returns a campaign, and the reference supplies
/// `sha256` text. It passes the campaign to `judge` and binds the receipt `judge` returns.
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
    let campaign = parse_unique(&data, &what)?;
    drop(data);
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
    drop(campaign);
    let members = object_of(&receipt, "the hit gate's receipt")?;
    let (result, cells) = summary(&receipt, members)?;
    let candidate = members.get("candidate").unwrap_or(&Value::Null);
    if !python::equal(candidate, commit) {
        let reason = Text::from("the hit gate judged another candidate than the commit");
        return Ok((demote(&result, &[reason])?, Object::new()));
    }
    let (q, client) = client_role(document)?;
    let hosts = placed(hosts)?;
    let (reasons, bound) = bind(&cells, members.get("seed"), q, client, &hosts)?;
    let result = if reasons.is_empty() {
        result
    } else {
        demote(&result, &reasons)?
    };
    Ok((result, bound))
}

fn summary<'r>(receipt: &Value, members: &'r Object) -> Result<(Value, Vec<Cell<'r>>), Refusal> {
    let what = "the hit gate's receipt";
    let verdict = member(members, "verdict", what)?.clone();
    let sha256 = canonical(receipt);
    let mut gate = Object::new();
    for name in GATE_PROVENANCE {
        gate.insert(name, members.get(name).cloned().unwrap_or(Value::Null));
    }
    let cells = object_of(
        member(members, "cells", what)?,
        "the hit gate's receipt's cells",
    )?;
    let mut summed = Object::new();
    let mut checked = Vec::with_capacity(cells.len());
    for (key, cell) in cells.iter() {
        let label = text!("hit-gate cell ", key);
        let cell = object_of(cell, &label)?;
        let verdict = member(cell, "verdict", &label)?;
        let mut entry = Object::new();
        entry.insert("verdict", verdict.clone());
        entry.insert("reasons", member(cell, "reasons", &label)?.clone());
        summed.insert(key.clone(), Value::Object(entry));
        checked.push(Cell {
            key,
            members: cell,
            verdict,
        });
    }
    gate.insert("cells", Value::Object(summed));
    let mut result = Object::new();
    result.insert("verdict", verdict);
    result.insert("reasons", Value::Array(Vec::new()));
    result.insert("receipt_sha256", Value::String(Text::from(sha256)));
    result.insert("gate", Value::Object(gate));
    if let Some(handoff) = members.get("handoff") {
        result.insert("handoff", handoff.clone());
    }
    Ok((Value::Object(result), checked))
}

fn client_role(document: &Value) -> Result<(&Object, &Text), Refusal> {
    let manifest = object_of(document, "the manifest")?;
    let qualification = "the qualification";
    let q = member(manifest, "qualification", "the manifest")?;
    let q = object_of(q, qualification)?;
    let interface = object_of(
        member(q, "interface", qualification)?,
        "the qualification's interface",
    )?;
    let roles = object_of(
        member(interface, "roles", "the qualification's interface")?,
        "the interface's roles",
    )?;
    roles
        .iter()
        .try_for_each(|(role, _)| hit_gate::unreserved("the interface's ", role))?;
    for (role, cases) in roles.iter() {
        let cell = member(q, "cell", qualification)?;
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

fn bind<'r>(
    cells: &[Cell<'r>],
    seed: Option<&Value>,
    q: &Object,
    client: &Text,
    hosts: &[Host<'_>],
) -> Result<(Vec<Text>, Object), Refusal> {
    let mut reasons = Vec::new();
    let mut digests = Digests::default();
    for &Cell {
        key,
        members: cell,
        verdict,
    } in cells
    {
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
        let runs = carried(key, runs, &mut digests)?;
        let identity = match cell.get("identity") {
            Some(Value::Object(identity)) => identity,
            Some(_) => return Err(not_object(text!("the identity of hit-gate cell ", key))),
            None => return Err(absent(text!("hit-gate cell ", key), "identity")),
        };
        let admitted = held(key, identity, client, hosts, &mut reasons)?;
        if !decided {
            continue;
        }
        let [workload, phase, share] = parts(key)?;
        let plan = positions(seed, q, key, [&workload, &phase, &share])?;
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
        for (position, &(place, id)) in plan.iter().zip(&runs) {
            if position.arm != Arm::B || position.null {
                continue;
            }
            let instance = instance.ok_or_else(|| {
                Refusal::fault(text!(
                    "hit-gate cell ",
                    key,
                    " holds no instance of its client role ",
                    client
                ))
            })?;
            let mut entry = Object::new();
            entry.insert("run", id.clone());
            entry.insert("workload", Value::String(workload.clone()));
            entry.insert("phase", Value::String(phase.clone()));
            entry.insert("client", instance.clone());
            digests.seen[place].bound = Some(Value::Object(entry));
        }
    }
    let bound = unshared(digests.seen, &mut reasons);
    Ok((reasons, bound))
}

/// Each digest that `out` receives has one carrying run, the run that bound it, so `seen` gives
/// `out` the order in which those digests were bound.
fn unshared(seen: Vec<Carried<'_>>, reasons: &mut Vec<Text>) -> Object {
    let mut out = Object::new();
    for Carried {
        digest,
        runs,
        bound,
    } in seen
    {
        let Some(entry) = bound else {
            continue;
        };
        if runs.len() > 1 {
            let mut names: Vec<Text> = runs
                .iter()
                .map(|(key, id)| text!(key, " ", python::str_of(id)))
                .collect();
            names.sort();
            reasons.push(text!(
                "hit-gate runs ",
                Text::join(" and ", names.iter()),
                " carry the same samples ",
                digest,
                ", so those samples bind no cell"
            ));
        } else {
            out.insert(digest.clone(), entry);
        }
    }
    out
}

fn carried<'r>(
    key: &'r Text,
    runs: &'r Value,
    digests: &mut Digests<'r>,
) -> Result<Vec<(usize, &'r Value)>, Refusal> {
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
            Ok((digests.carry(digest, key, id), id))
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
        if hit_gate::RECORDS.iter().any(|record| *role == *record) {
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
                let admission = member(host.members, "admitted", text!("host ", host.name))?;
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
                let clock = member(host.members, "clock", text!("host ", host.name))?;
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
    seed: Option<&Value>,
    q: &Object,
    key: &Text,
    [workload, phase, share]: [&Text; 3],
) -> Result<Vec<Position>, Refusal> {
    let seed = seed.ok_or_else(|| absent("the hit gate's receipt", "seed"))?;
    let Value::Integer(seed) = seed else {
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
    let what = "the qualification's protocol";
    let protocol = member(q, "protocol", "the qualification")?;
    let protocol = object_of(protocol, what)?;
    let count = |key: &str| -> Result<u32, Refusal> {
        match member(protocol, key, what)? {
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
