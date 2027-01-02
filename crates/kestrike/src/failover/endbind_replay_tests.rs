//! Replays committed traces of the binding-end model `quint/endbind.qnt`
//! against [`Reconciler::end_attach_bound`], [`Reconciler::end_attach`],
//! [`Reconciler::detachable`] and [`Reconciler::release_attach`] over the
//! simulated store, and its other writers' proposals against the volume
//! record's successor rule through [`Client::replace`]: the rule gives a
//! live attach no instance that another attach or ended entry binds.
//!
//! # Threads
//!
//! The replay thread owns the simulated store. A `begin` step starts the
//! operation of one of the model's two processes on its own thread
//! ([`Op::start`]), over a [`Proxy`](super::replay_driver::Proxy) store that sends each request to the replay
//! thread and blocks for the reply, as the creation replay does. `begin` requires the operation's first message
//! to be a request and leaves it pending. A `read` step requires the pending request to be a read of the record
//! the step names, and a `write`, `commit`, `lost` or `hold` step requires a write of it; the step performs it,
//! replies, and receives the next message: a request while the step records no result, or the operation's
//! result, which must equal the step's. One production store request falls on each model step.
//!
//! # Actions
//!
//! | Model action | Event `act` | Production |
//! | --- | --- | --- |
//! | `begin` of `end` | `begin` | [`Reconciler::end_attach_bound`] with the test instance of the step's `lookup`, or [`Reconciler::end_attach`] where the lookup is 0, of the host's latest entry, whose number the driver reads from the stored record at this step, standing for the caller's survey |
//! | `begin` of `gone` | `begin` | [`Reconciler::detachable`] and, under its witness, [`Reconciler::release_attach`] with two clean listings one time unit apart, each with the shard record the replay read from its store at that step |
//! | `request` | `read`, `write` | the pending request under [`Arm::Pass`] |
//! | `unknown` | `commit`, `lost`, `hold` | the pending write under `Arm::Timeout { commit: true }`, `Arm::Timeout { commit: false }` or [`Arm::Hold`] |
//! | `deliver` | `deliver` | `Shared::release`, whose outcome must equal the step's result |
//! | `touch` | `touch` | another client's read of the shard record and [`Client::replace`] of it with its own value, which moves its version alone |
//! | `bind` | `bind` | the driver's own read of the volume record and [`Client::replace`] of it with the entry's kind and instance changed, which `VolumeRecord::succeeds` admits or refuses |
//!
//! # Comparison
//!
//! Before each step runs, the action the trace records for it must be the
//! one its event names. After every step, `init` included, the stored
//! volume record, read as [`Seen`], must equal the model's, the shard record's
//! commits must number the model's version, and the shard record must equal
//! the one the trace began on in every field: the model gives it no value of
//! its own, because no step of the model changes one.
//!
//! Model host 1 is the owner, host 2 the spare host and host 3 the host
//! after it; model instance `i` is the test instance of model host `i`, and
//! instance 0 is no instance. The volume is the shard's active volume. The
//! shard record names the owner at `E = 1` and no standby, as the model's
//! fixed shard record does. A trace starts on the record of its root
//! ([`root`]): the owner's activated record with the root's entries, every
//! entry of [`ERA`]. A model version is the record's commit count.
//!
//! The model ends an end with `ended` after its write and `found` over an
//! entry it found ended; [`Reconciler::end_attach_bound`] returns `Ok` for
//! both, which the replay renders `ok` where the witness names the step's
//! host and entry and no role. The model's refusals `nolive`, `named`,
//! `norow` and `taken` are [`ReconcileError::Conflict`], rendered
//! `conflict`. A gone mark's `nowitness` is the `Conflict` of
//! `detachable` and its `moved` that of `release_attach`; its `gone` and
//! `found` are `Ok`, rendered `ok` with the model number of the witness's
//! instance, which must equal the instance the model's process holds as
//! its witness. No committed trace holds `moved`.
//!
//! # Reach
//!
//! Every trace is of a shard record of `Shared` reach: [`replay`] refuses
//! a store whose shard record is of another reach, and
//! [`ReconcileError::SingleReach`] is a result that fails a step
//! ([`failure`]). [`Reconciler::detachable`] and
//! [`Reconciler::release_attach`] take the shard record their caller read,
//! so a gone mark's `begin` reads it from the replay's store and both
//! calls get that record.

use std::collections::BTreeSet;

use serde_json::Value;

use super::replay_driver::{Message, Op, Reply, states};
use super::{activated, bump, commits, seeded_with, shard_held, stored_volume};
use crate::failover::attachments::InstanceId;
use crate::failover::reconcile::{
    Detachable, Listing, ReconcileError, Reconciler, Settle, StandbyGate,
};
use crate::failover::records::{ERA, EventKind, Host, Reach, Record, ShardRecord, VolumeRecord};
use crate::failover::sim::{host, instance_of_host};
use crate::replay_trace;
use crate::storage::store::sim::{Arm, AsReconciler, MemLog};
use crate::storage::store::{Client, Key, Outcome, Refusal, Store, StoreError, Write};
use crate::storage::store_tests::{OWNER, SPARE, client, record, shard as sid};

const MODEL: &[u8] = include_bytes!("../../../../quint/endbind.qnt");
/// The model's `step`, whose six choices the replay drives, with the draws of their arguments.
const STEP: &str = "  action step = any {
    nondet p = PROCS.oneOf()
    nondet op = OPS.oneOf()
    nondet h = HOSTS.oneOf()
    nondet lookup = LOOKUPS.oneOf()
    begin(p, op, h, lookup),
    nondet p = PROCS.oneOf()
    request(p),
    nondet p = PROCS.oneOf()
    nondet fault = FAULTS.oneOf()
    unknown(p, fault),
    deliver,
    touch,
    nondet e = st.entries.indices().oneOf()
    nondet kind = KINDS.oneOf()
    nondet inst = LOOKUPS.oneOf()
    bind(e, kind, inst),
  }";
const STATE: &str = "endbindCase::endbind::st";

/// Each named trace beside its committed text.
macro_rules! fixtures {
    ($($name:literal),* $(,)?) => {
        [$(($name, include_str!(concat!("endbind_replay_fixtures/", $name, ".itf.json")))),*]
    };
}

/// The committed traces of the model: directed recipes and seeded runs of twenty-four steps of the
/// model's `step` in each of the four roots, each named `step_`, its root and its seed in hexadecimal.
const FIXTURES: [(&str, &str); 29] = fixtures![
    "binding_end",
    "racing_ends",
    "gone_instance_is_free",
    "stored_record",
    "unknown_outcomes_of_the_end",
    "write_back_outcomes",
    "racing_write_backs",
    "held_end_refused_after_a_binding",
    "other_writers_proposals",
    "racing_gone_marks",
    "gone_mark_meets_a_shared_instance",
    "gone_write_outcomes",
    "end_meets_an_ended_entrys_instance",
    "step_stuck_3155",
    "step_stuck_3156",
    "step_stuck_3157",
    "step_stuck_3158",
    "step_free_3175",
    "step_free_3176",
    "step_free_3177",
    "step_free_3178",
    "step_stored_3195",
    "step_stored_3196",
    "step_stored_3197",
    "step_stored_3198",
    "step_ended_31b5",
    "step_ended_31b6",
    "step_ended_31b7",
    "step_ended_31b8",
];

/// The production host of model host 1, 2 or 3: the owner, the spare host and the host after it.
fn host_of(model: u64) -> Option<Host> {
    [OWNER, SPARE, SPARE + 1]
        .get(usize::try_from(model.checked_sub(1)?).ok()?)
        .map(|&h| host(h))
}

/// The production instance of model instance 1, 2 or 3, the test instance of that model host; `None` for 0, no
/// instance, and for a number outside the model.
fn instance_of(model: u64) -> Option<InstanceId> {
    host_of(model).map(instance_of_host)
}

/// The model number of a stored entry's instance: 0 for none, and `None` for an instance of no model host.
fn modeled_instance(instance: Option<InstanceId>) -> Option<u64> {
    match instance {
        None => Some(0),
        Some(bound) => (1..=3).find(|&model| instance_of(model) == Some(bound)),
    }
}

/// One entry in model units: its host, its kind and the instance it binds, 0 for none.
type Entry = (u64, String, u64);

/// The stored volume record in model units: its entries in number order and its version, the record's commit
/// count.
type Seen = (Vec<Entry>, u64);

/// The entries the model's root `name` starts on (`start` in `quint/endbind.qnt`), `None` for another name.
fn root(name: &str) -> Option<Vec<(u64, EventKind, u64)>> {
    use EventKind::{Attach, Detach, Ended, Gone};
    Some(match name {
        "stuck" => vec![(1, Attach, 1), (2, Attach, 2), (3, Attach, 0)],
        "free" => vec![(1, Attach, 1), (2, Gone, 2), (2, Attach, 0), (3, Attach, 0)],
        "stored" => vec![
            (1, Attach, 1),
            (2, Ended, 0),
            (3, Attach, 0),
            (3, Detach, 0),
            (3, Attach, 0),
        ],
        "ended" => vec![(1, Attach, 1), (2, Ended, 2), (3, Attach, 0)],
        _ => return None,
    })
}

/// The volume record a trace of root `name` starts on: the owner's activated record, whose one entry is the
/// owner's attach, with the root's later entries pushed behind it and each entry's kind and instance set.
fn seeded(name: &str) -> Result<VolumeRecord, String> {
    let entries = root(name).ok_or(format!("fixture root {name}"))?;
    let mut held = stored_volume(&activated(), record().active);
    for (at, &(model, kind, instance)) in entries.iter().enumerate() {
        if at > 0 {
            held.push(EventKind::Attach, host_of(model).ok_or("root host")?, ERA)
                .ok_or("root entry")?;
        }
        let entry = held.events.get_mut(at).ok_or("root entry")?;
        if entry.host != host_of(model).ok_or("root host")? {
            return Err("root owner".into());
        }
        (entry.kind, entry.instance) = (kind, instance_of(instance));
    }
    Ok(held)
}

/// The [`Seen`] of the stored volume record.
fn seen(held: &VolumeRecord, version: usize) -> Result<Seen, String> {
    let entries = held
        .events
        .iter()
        .zip(0..)
        .map(|(event, at)| {
            let kind = match event.kind {
                EventKind::Attach => "attach",
                EventKind::Detach => "detach",
                EventKind::Ended => "ended",
                EventKind::Gone => "gone",
                EventKind::Force => return Err(format!("entry {event:?}")),
            };
            let model = (1..=3).find(|&model| host_of(model) == Some(event.host));
            match (model, modeled_instance(event.instance)) {
                (Some(model), Some(instance)) if event.seq == at => {
                    Ok((model, kind.to_owned(), instance))
                }
                _ => Err(format!("entry {event:?}")),
            }
        })
        .collect::<Result<_, _>>()?;
    Ok((entries, version as u64))
}

/// The [`Seen`] of a model state.
fn modeled(model: &Value) -> Result<Seen, String> {
    let entries = model["entries"]
        .as_array()
        .ok_or("model entries")?
        .iter()
        .map(|entry| {
            Some((
                entry["host"].as_u64()?,
                entry["kind"].as_str()?.to_owned(),
                entry["inst"].as_u64()?,
            ))
        })
        .collect::<Option<_>>()
        .ok_or("model entry")?;
    Ok((entries, model["ver"].as_u64().ok_or("model ver")?))
}

/// The result string of an operation's error, in the replay's words: [`ReconcileError::Conflict`] is `refused`,
/// the word the caller gives for its place; a condition refusal is `condition`; an unknown write outcome is
/// `unknown`; any other error renders as its `Debug` text, which equals no model result. The traces are of a
/// record of `Shared` reach, so [`ReconcileError::SingleReach`] is a result no step may give: it renders as
/// `single reach refused`, which fails the step's comparison.
fn failure(error: ReconcileError, refused: &str) -> String {
    match error {
        ReconcileError::Conflict => refused.into(),
        ReconcileError::SingleReach => "single reach refused".into(),
        ReconcileError::Store(StoreError::Refused(Refusal::Condition)) => "condition".into(),
        ReconcileError::Store(StoreError::Unknown) => "unknown".into(),
        error => format!("{error:?}"),
    }
}

/// How the replay maps a model step to production. `Faithful` is the mapping of the module doc; each other
/// variant changes one row of it and serves as a negative control.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    Faithful,
    /// An end passes the test instance of its own host, whatever the step's `lookup` names.
    OwnInstance,
    /// An end asks for the entry after its host's latest one.
    OtherEntry,
    /// An end's success is held to a witness of the entry after the one it ended.
    OtherWitness,
    /// A `begin` step also bumps the shard record, as its owner.
    ShardBumped,
    /// A write of the shard record commits its value with the attempt raised by one, under the operation's own
    /// version condition.
    BackAttempt,
    /// A gone mark takes a witness the driver made for its host's test instance, with no `detachable` call.
    ForgedWitness,
    /// A `bind` step issues no write.
    BindDropped,
    TouchDropped,
    /// A `hold` step writes under `Arm::Timeout { commit: false }`, so the store parks nothing and a later
    /// `deliver` applies nothing.
    HeldDropped,
    /// A write the store refuses on its condition is answered `Committed` at the version after the expected one,
    /// with the store unchanged.
    AcknowledgesRefused,
}

/// One replayed step: its event's `act`, `op`, `key` and `res`, and whether the step gave an entry its first
/// instance in the model. A `bind` step's `key` field holds the kind it proposes.
type Step = (String, String, String, String, bool);

/// Replays one trace and returns the [`Step`] of every state, `init` first.
///
/// # Errors
///
/// Before any state replays, the errors of [`states`] for a trace that fails to parse, records a stale model
/// digest, holds a malformed big integer, holds no state array or holds another state count than its steps, and
/// `fixture root` for a trace that names no root of the model.
///
/// Then the error of the first state that fails, in one of three forms:
///
/// - `event <field>` for an event field that is missing or of another type; `event proc range` for a process
///   other than 0 and 1; `event key` for a record other than `shard` and `volume`; `event kind` and `event inst`
///   for a `bind` step's kind or instance outside the model; `model <field>` for such a field of the model's
///   record; and `version` when [`Driver::AcknowledgesRefused`] acknowledges a write that expects the last
///   version.
/// - `action <index>: the event names another action` when the trace's recorded action differs, and
///   `action <index>: unknown action <act>` for an action the replay drives nothing for, `init` after state 0
///   included.
/// - `<act> at <index>: <what>` for a divergence between production and the model, where `<what>` is one of:
///   - `the process already runs an operation` or `the process runs no operation`;
///   - `no operation <op>`, `no host <h>` or `no instance <lookup>` when a `begin` step names an operation, host
///     or lookup outside the model, and `the host holds no entry` for a host with no entry to end;
///   - `the operation issued no request`, `the operation reads <key>`, `the operation writes <key>`, `the
///     operation ended <result>` or `the operation is gone`, as the shared driver gives them;
///   - `result <result>, modeled <result>` when the results differ, where an end that returns another witness than
///     its step names gives the witness's `Debug` text as its result;
///   - `the operation continues, modeled <result>` when the operation issues a request at a step that records a
///     result;
///   - `delivered <outcome>, modeled <result>` when a `deliver` step applies another outcome than the step
///     records, and `delivered <outcomes>` for any outcome list other than empty, one commit or one condition
///     refusal;
///   - `no entry <number>` when a `bind` step names no entry of the stored record, `proposal <verdict>, modeled
///     <result>` when the successor rule's verdict differs from the step's, and the error's `Debug` text for any
///     other failure of the driver's own read or write;
///   - `entry <event>` when a stored entry has no model counterpart: a forced detach, a host or an instance
///     outside the model, or a number other than its place;
///   - `stored <seen>, modeled <seen>` when the [`Seen`] tuples differ, `<n> shard writes, modeled version
///     <version>` when the commits of the shard record since the trace began, plus one, are not the version the
///     step records, and `the shard record holds <record>, the trace began on <record>` when a field of the
///     shard record changed.
fn replay(json: &str, driver: Driver) -> Result<Vec<Step>, String> {
    let (states, meta) = states(json, MODEL, "endbind")?;
    let store = seeded_with(seeded(meta["root"].as_str().ok_or("fixture root")?)?);
    let volume = record().active;
    let shard = commits(&store, Key::Shard(sid()));
    let kept = shard_held(&store);
    if kept.reach != Reach::Shared {
        return Err("the trace's shard record is not of shared reach".into());
    }
    let key_of = |key: &str| match key {
        "shard" => Ok(Key::Shard(sid())),
        "volume" => Ok(Key::Volume(volume)),
        _ => Err("event key"),
    };

    let mut runs: [Option<Op>; 2] = [None, None];
    let mut reached = Vec::new();
    for (i, state) in states.iter().enumerate() {
        let model = &state[STATE];
        let ev = &model["ev"];
        let text = |key: &str| ev[key].as_str().ok_or(format!("event {key}"));
        let number = |key: &str| ev[key].as_u64().ok_or(format!("event {key}"));
        let (act, op, key, res) = (text("act")?, text("op")?, text("key")?, text("res")?);
        let proc = number("proc")? as usize;
        let fail = |what: String| format!("{act} at {i}: {what}");
        let taken = match act {
            "read" | "write" => "request",
            "commit" | "lost" | "hold" => "unknown",
            act => act,
        };
        if state["mbt::actionTaken"] != taken {
            return Err(format!("action {i}: the event names another action"));
        }
        match act {
            "init" if i == 0 => {}
            "begin" => {
                if runs.get(proc).ok_or("event proc range")?.is_some() {
                    return Err(fail("the process already runs an operation".into()));
                }
                let (h, lookup) = (number("h")?, number("lookup")?);
                let target = host_of(h).ok_or_else(|| fail(format!("no host {h}")))?;
                let latest = stored_volume(&store, volume)
                    .latest(target)
                    .map(|(seq, _)| seq)
                    .ok_or_else(|| fail("the host holds no entry".into()))?;
                if driver == Driver::ShardBumped {
                    bump(&store);
                }
                let run = match op {
                    "end" => {
                        let bound = match (driver, lookup) {
                            (Driver::OwnInstance, _) => Some(instance_of_host(target)),
                            (_, 0) => None,
                            (_, lookup) => Some(
                                instance_of(lookup)
                                    .ok_or_else(|| fail(format!("no instance {lookup}")))?,
                            ),
                        };
                        let seq = latest + u32::from(driver == Driver::OtherEntry);
                        Op::start(move |proxy| {
                            let mut reconciler =
                                Reconciler::new(Client::open(proxy, MemLog::default()).unwrap());
                            let gate = StandbyGate::qualified();
                            let ended = match bound {
                                None => reconciler.end_attach(&gate, sid(), volume, target, seq),
                                Some(_) => reconciler.end_attach_bound(
                                    &gate,
                                    super::ZONE,
                                    sid(),
                                    volume,
                                    target,
                                    seq,
                                    &super::row(target, bound),
                                    &[],
                                    &[],
                                    crate::failover::reconcile::Judged::Exempt,
                                ),
                            };
                            let witnessed = seq + u32::from(driver == Driver::OtherWitness);
                            let named = format!(
                                "AttachEnded {{ volume: {volume:?}, host: {target:?}, seq: {witnessed}, named: false }}"
                            );
                            match ended {
                                Ok(ended) if format!("{ended:?}") == named => "ok".into(),
                                Ok(ended) => format!("{ended:?}"),
                                Err(error) => failure(error, "conflict"),
                            }
                        })
                    }
                    "gone" => {
                        // The caller of a gone mark reads the shard record and hands it to both calls, which
                        // issue no request for it: the replay reads it from its store as this step finds it.
                        let tenure = shard_held(&store);
                        Op::start(move |proxy| {
                            let mut reconciler =
                                Reconciler::new(Client::open(proxy, MemLog::default()).unwrap());
                            let witness = if driver == Driver::ForgedWitness {
                                Detachable::forged(
                                    super::ZONE,
                                    volume,
                                    target,
                                    latest,
                                    instance_of_host(target),
                                )
                            } else {
                                match reconciler.detachable(super::ZONE, &tenure, volume, target, &[], &[]) {
                                    Ok(witness) => witness,
                                    Err(error) => return failure(error, "nowitness"),
                                }
                            };
                            let clean = |at: u64| Listing { at, instances: &[] };
                            let timing = Settle {
                                requested: 0,
                                settle: 1,
                            };
                            let gate = StandbyGate::qualified();
                            let listings = [clean(1), clean(2)];
                            match reconciler.release_attach(&gate, &tenure, tenure.standby, &witness, &listings, timing, &[], &[], || Err(crate::failover::attachments::Unlisted)) {
                                Ok(()) => match modeled_instance(Some(witness.instance())) {
                                    Some(instance) => format!("ok {instance}"),
                                    None => format!("{witness:?}"),
                                },
                                Err(error) => failure(error, "moved"),
                            }
                        })
                    }
                    op => return Err(fail(format!("no operation {op}"))),
                }
                .map_err(fail)?;
                if let Message::Done(result) = run.pending() {
                    return Err(fail(format!("the operation ended {result}")));
                }
                runs[proc] = Some(run);
            }
            "read" | "write" | "commit" | "lost" | "hold" => {
                let run = runs
                    .get_mut(proc)
                    .ok_or("event proc range")?
                    .as_mut()
                    .ok_or_else(|| fail("the process runs no operation".into()))?;
                let key = key_of(key)?;
                let mut inner = AsReconciler(store.clone());
                let reply = if act == "read" {
                    run.read_of(&key).map_err(fail)?;
                    Reply::Read(inner.read(&key))
                } else {
                    let mut write = run.write_of(&key).map_err(fail)?.clone();
                    if let (Driver::BackAttempt, Key::Shard(_), Write::Exact { value, .. }) =
                        (driver, key, &mut write)
                    {
                        let mut raised = ShardRecord::decode(value)
                            .map_err(|error| fail(format!("{error:?}")))?;
                        raised.attempts += 1;
                        *value = raised.encode();
                    }
                    match act {
                        "commit" => store.schedule(Arm::Timeout { commit: true }),
                        "lost" => store.schedule(Arm::Timeout { commit: false }),
                        "hold" if driver == Driver::HeldDropped => {
                            store.schedule(Arm::Timeout { commit: false });
                        }
                        "hold" => store.schedule(Arm::Hold),
                        _ => {}
                    }
                    let outcome = inner.write(&key, &write);
                    Reply::Write(match (outcome, &write) {
                        (
                            Outcome::NotCommitted(Refusal::Condition),
                            Write::Exact { expect, .. },
                        ) if driver == Driver::AcknowledgesRefused => {
                            Outcome::Committed(expect.next().ok_or("version")?)
                        }
                        (outcome, _) => outcome,
                    })
                };
                run.answer(reply).map_err(fail)?;
                // The model ends an end with `ended` or `found` and refuses it for one of four reasons;
                // production returns `Ok` and `Conflict`. A gone mark's `gone` and `found` are `Ok` under the
                // witness whose instance the model's process holds.
                let witnessed = || {
                    let procs = model["procs"]["#map"].as_array()?;
                    let held = procs.iter().find(|row| row[0] == proc)?;
                    held[1]["wit"].as_u64()
                };
                let expected = match (op, res) {
                    ("end", "ended" | "found") => "ok".into(),
                    ("end", "nolive" | "named" | "norow" | "taken") => "conflict".into(),
                    ("gone", "gone" | "found") => {
                        format!("ok {}", witnessed().ok_or("model wit")?)
                    }
                    (_, res) => res.to_owned(),
                };
                match run.pending() {
                    Message::Done(result) if expected.is_empty() => {
                        return Err(fail(format!("the operation ended {result}")));
                    }
                    Message::Done(result) if *result != expected => {
                        return Err(fail(format!("result {result}, modeled {expected}")));
                    }
                    Message::Done(_) => {
                        let run = runs[proc].take().expect("the run");
                        run.finish().map_err(fail)?;
                    }
                    _ if !expected.is_empty() => {
                        return Err(fail(format!("the operation continues, modeled {expected}")));
                    }
                    _ => {}
                }
            }
            "deliver" => {
                let outcomes = store.release();
                let landed = match outcomes.as_slice() {
                    [] => "nothing",
                    [Outcome::Committed(_)] => "committed",
                    [Outcome::NotCommitted(Refusal::Condition)] => "refused",
                    outcomes => return Err(fail(format!("delivered {outcomes:?}"))),
                };
                if landed != res {
                    return Err(fail(format!("delivered {landed}, modeled {res}")));
                }
            }
            "touch" if driver == Driver::TouchDropped => {}
            "touch" => {
                let mut other = client(&store);
                let read = (other.read::<ShardRecord>(Key::Shard(sid())))
                    .map_err(|error| fail(format!("{error:?}")))?;
                (other.replace(&read, *read.value()))
                    .map_err(|error| fail(format!("{error:?}")))?;
            }
            "bind" if driver == Driver::BindDropped => {}
            "bind" => {
                let (entry, instance) = (number("seq")?, number("inst")?);
                let kind = match text("kind")? {
                    "attach" => EventKind::Attach,
                    "ended" => EventKind::Ended,
                    "gone" => EventKind::Gone,
                    _ => return Err("event kind".into()),
                };
                let instance = match instance {
                    0 => None,
                    instance => Some(instance_of(instance).ok_or("event inst")?),
                };
                let mut other = client(&store);
                let read = other
                    .read::<VolumeRecord>(Key::Volume(volume))
                    .map_err(|error| fail(format!("{error:?}")))?;
                let mut next = read.value().clone();
                let proposed = next
                    .events
                    .iter_mut()
                    .find(|event| u64::from(event.seq) == entry)
                    .ok_or_else(|| fail(format!("no entry {entry}")))?;
                (proposed.kind, proposed.instance) = (kind, instance);
                let verdict = match other.replace(&read, next) {
                    Ok(_) => "admitted",
                    Err(StoreError::Successor(_)) => "refused",
                    Err(error) => return Err(fail(format!("{error:?}"))),
                };
                if verdict != res {
                    return Err(fail(format!("proposal {verdict}, modeled {res}")));
                }
            }
            action => return Err(format!("action {i}: unknown action {action}")),
        }

        let held = stored_volume(&store, volume);
        let stored = seen(&held, commits(&store, Key::Volume(volume))).map_err(fail)?;
        let modeled = modeled(model)?;
        if stored != modeled {
            return Err(fail(format!("stored {stored:?}, modeled {modeled:?}")));
        }
        let version = model["shard"].as_u64().ok_or("model shard")?;
        let written = commits(&store, Key::Shard(sid())) - shard;
        if written as u64 + 1 != version {
            return Err(fail(format!(
                "{written} shard writes, modeled version {version}"
            )));
        }
        let tenure = shard_held(&store);
        if tenure != kept {
            return Err(fail(format!(
                "the shard record holds {tenure:?}, the trace began on {kept:?}"
            )));
        }
        let before = model["was"].as_array().ok_or("model was")?;
        let bound = (before.iter().zip(&modeled.0))
            .any(|(was, now)| was["inst"].as_u64() == Some(0) && now.2 != 0);
        let what = if act == "bind" { text("kind")? } else { key };
        reached.push((
            act.to_owned(),
            op.to_owned(),
            what.to_owned(),
            res.to_owned(),
            bound,
        ));
    }
    // An operation the trace leaves running is blocked in its pending request. Dropping its `Op` ends that request
    // with no reply and joins the operation.
    drop(runs);
    Ok(reached)
}

fn fixture(name: &str) -> &'static str {
    FIXTURES
        .iter()
        .find(|(fixture, _)| *fixture == name)
        .unwrap()
        .1
}

/// Every committed trace replays with each request, each result and the stored volume record equal to the model's
/// at every state. The directed traces alone reach `init` and every event `act` the six choices of the model's
/// `step` record, `request` as `read` and `write` and `unknown` as `commit`, `lost` and `hold`; they end each
/// operation with every result the committed traces hold for it, the four refusals of an end among them; an end's write
/// gives an entry its first instance (the binding end) and ends one as it stands; a held write of each operation
/// is delivered and refused; and another writer's proposal is admitted as the entry stays an attach and in the
/// write that ends it, and refused for each kind it proposes. The gone mark's `moved` is absent from the pinned
/// outcomes: no committed trace holds it. A model change that moves the seeded runs leaves that coverage
/// standing. The model's `step` is pinned, so a model whose `step` chooses among other actions fails here.
#[test]
fn committed_endbind_traces_replay_and_reach_every_step_choice() {
    let mut reached = BTreeSet::new();
    for (name, json) in FIXTURES {
        let steps =
            replay(json, Driver::Faithful).unwrap_or_else(|error| panic!("{name}: {error}"));
        if !name.starts_with("step_") {
            reached.extend(steps);
        }
    }
    assert_eq!(
        replay_trace::step_line(std::str::from_utf8(MODEL).unwrap(), STEP),
        Ok(())
    );
    let actions: BTreeSet<&str> = reached.iter().map(|(act, ..)| act.as_str()).collect();
    assert_eq!(
        actions,
        BTreeSet::from([
            "begin", "bind", "commit", "deliver", "hold", "init", "lost", "read", "touch", "write"
        ])
    );
    let outcomes: BTreeSet<(&str, &str, &str, &str, bool)> = reached
        .iter()
        .filter(|(act, _, _, res, bound)| {
            (!res.is_empty() || *bound)
                && matches!(act.as_str(), "read" | "write" | "deliver" | "bind")
        })
        .map(|(act, op, key, res, bound)| {
            (
                act.as_str(),
                op.as_str(),
                key.as_str(),
                res.as_str(),
                *bound,
            )
        })
        .collect();
    assert_eq!(
        outcomes,
        BTreeSet::from([
            ("bind", "bind", "attach", "admitted", true),
            ("bind", "bind", "attach", "refused", false),
            ("bind", "bind", "ended", "admitted", true),
            ("bind", "bind", "ended", "refused", false),
            ("bind", "bind", "gone", "refused", false),
            ("deliver", "end", "shard", "committed", false),
            ("deliver", "end", "shard", "refused", false),
            ("deliver", "end", "volume", "committed", false),
            ("deliver", "end", "volume", "refused", false),
            ("deliver", "gone", "volume", "committed", false),
            ("deliver", "gone", "volume", "refused", false),
            ("read", "end", "shard", "named", false),
            ("read", "end", "shard", "nolive", false),
            ("read", "end", "shard", "norow", false),
            ("read", "end", "shard", "taken", false),
            ("read", "gone", "volume", "found", false),
            ("read", "gone", "volume", "nowitness", false),
            ("write", "end", "shard", "conflict", false),
            ("write", "end", "shard", "ended", false),
            ("write", "end", "shard", "found", false),
            ("write", "end", "volume", "", true),
            ("write", "end", "volume", "condition", false),
            ("write", "gone", "volume", "condition", false),
            ("write", "gone", "volume", "gone", false),
        ])
    );
    // The end of an entry that binds its instance writes too, and gives no instance.
    assert!(reached.contains(&(
        "write".into(),
        "end".into(),
        "volume".into(),
        String::new(),
        false
    )));
}

/// A [`Seen`] from entries written `(host, kind, instance)`.
fn record_of(entries: &[(u64, &str, u64)], version: u64) -> Seen {
    let entries = entries
        .iter()
        .map(|&(h, kind, instance)| (h, kind.to_owned(), instance))
        .collect();
    (entries, version)
}

/// A text of the model whose `step` holds one more choice is refused, also beside the committed declaration in a
/// comment.
#[test]
fn negative_control_an_endbind_model_whose_step_holds_one_more_choice_is_refused() {
    replay_trace::refuses_a_grown_step(MODEL, STEP);
}

/// Each wrong driver changes one row of the action map, and the replay refuses it at the first state the row
/// shows in. An end that passes its host's own instance goes on to its write where the model refuses for no row.
/// An end asked for another entry refuses where the model's end goes on. A gone mark under a witness the driver
/// made issues its write one read early. A dropped proposal leaves the stored record behind the model's. A held
/// write that is lost delivers nothing where the model commits it. A refused write that is acknowledged sends the
/// end on to its shard reread where the model ends it on its condition. An end held to a witness of another
/// entry fails the result comparison at the first end that returns. A bumped shard record fails the comparison
/// of its version at that step. A write-back that raises the attempt under the end's own version condition commits
/// once and returns the end's witness, and the comparison of the shard record's value alone refuses it.
#[test]
fn negative_control_a_driver_that_changes_one_row_fails_the_endbind_replay() {
    assert_eq!(
        replay(fixture("binding_end"), Driver::OwnInstance).unwrap_err(),
        "read at 3: the operation continues, modeled conflict"
    );
    assert_eq!(
        replay(fixture("binding_end"), Driver::OtherEntry).unwrap_err(),
        "read at 9: the operation ended conflict"
    );
    let forged = replay(fixture("binding_end"), Driver::ForgedWitness).unwrap_err();
    assert!(
        forged.starts_with("read at 26: the operation writes Volume("),
        "{forged}"
    );
    // held_end_refused_after_a_binding: another writer binds instance 3 to host 3's attach at state 5.
    let stored = record_of(&[(1, "attach", 1), (2, "attach", 2), (3, "attach", 0)], 1);
    let model = record_of(&[(1, "attach", 1), (2, "attach", 2), (3, "attach", 3)], 2);
    assert_eq!(
        replay(
            fixture("held_end_refused_after_a_binding"),
            Driver::BindDropped
        )
        .unwrap_err(),
        format!("bind at 5: stored {stored:?}, modeled {model:?}")
    );
    // unknown_outcomes_of_the_end: the end of host 2 is held at state 16 and delivered at state 17.
    assert_eq!(
        replay(fixture("unknown_outcomes_of_the_end"), Driver::HeldDropped).unwrap_err(),
        "deliver at 17: delivered nothing, modeled committed"
    );
    // racing_ends: the second end's write refuses on its condition at state 8.
    assert_eq!(
        replay(fixture("racing_ends"), Driver::AcknowledgesRefused).unwrap_err(),
        "write at 8: the operation continues, modeled condition"
    );
    // binding_end: the end of host 2 returns at state 11, the first end that does; the first operation begins at
    // state 1.
    let witness = replay(fixture("binding_end"), Driver::OtherWitness).unwrap_err();
    assert!(
        witness.starts_with("write at 11: result AttachEnded {")
            && witness.ends_with("seq: 1, named: false }, modeled ok"),
        "{witness}"
    );
    assert_eq!(
        replay(fixture("binding_end"), Driver::ShardBumped).unwrap_err(),
        "begin at 1: 1 shard writes, modeled version 1"
    );
    // binding_end: the end of host 2 writes the shard record back at state 11, the first write-back.
    let kept = shard_held(&seeded_with(seeded("stuck").unwrap()));
    let raised = ShardRecord {
        attempts: kept.attempts + 1,
        ..kept
    };
    assert_eq!(
        replay(fixture("binding_end"), Driver::BackAttempt).unwrap_err(),
        format!("write at 11: the shard record holds {raised:?}, the trace began on {kept:?}")
    );
    assert_eq!(
        replay(fixture("write_back_outcomes"), Driver::TouchDropped).unwrap_err(),
        "touch at 5: 0 shard writes, modeled version 2"
    );
}

/// A trace altered in one compared field of one state fails at that state, through the comparison that reads the
/// field: each field of an entry, the record's version, an event's result, key, lookup, host, operation and
/// process, the instance of a process's witness, a proposal's verdict, entry, kind and instance, a delivery's
/// result and the recorded action. A stale model digest, a missing state or another root fails the trace before
/// any state replays.
#[test]
fn negative_control_an_altered_endbind_trace_fails_at_the_altered_state() {
    // The replay's error for the trace `name` with the field at `pointer` of its state `state` set to `value`.
    let altered = |name: &str, state: usize, pointer: &str, value: Value| {
        let mut trace: Value = serde_json::from_str(fixture(name)).unwrap();
        *trace["states"][state][STATE].pointer_mut(pointer).unwrap() = value;
        replay(&trace.to_string(), Driver::Faithful).unwrap_err()
    };
    let number = |value: u64| serde_json::json!({ "#bigint": value.to_string() });
    let text = |value: &str| Value::from(value);
    let stored = record_of(&[(1, "attach", 1), (2, "ended", 2), (3, "ended", 3)], 3);
    let other = record_of(&[(1, "attach", 1), (2, "ended", 2), (3, "ended", 2)], 3);
    assert_eq!(
        altered("binding_end", 18, "/entries/2/inst", number(2)),
        format!("write at 18: stored {stored:?}, modeled {other:?}")
    );
    let live = record_of(&[(1, "attach", 1), (2, "ended", 2), (3, "attach", 3)], 3);
    assert_eq!(
        altered("binding_end", 18, "/entries/2/kind", text("attach")),
        format!("write at 18: stored {stored:?}, modeled {live:?}")
    );
    let moved = record_of(&[(3, "attach", 1), (2, "ended", 2), (3, "ended", 3)], 3);
    assert_eq!(
        altered("binding_end", 18, "/entries/0/host", number(3)),
        format!("write at 18: stored {stored:?}, modeled {moved:?}")
    );
    let ended = record_of(&[(1, "attach", 1), (2, "ended", 2), (3, "attach", 0)], 2);
    let late = record_of(&[(1, "attach", 1), (2, "ended", 2), (3, "attach", 0)], 3);
    assert_eq!(
        altered("binding_end", 10, "/ver", number(3)),
        format!("write at 10: stored {ended:?}, modeled {late:?}")
    );
    assert_eq!(
        altered("binding_end", 3, "/ev/res", text("")),
        "read at 3: the operation ended conflict"
    );
    assert_eq!(
        altered("binding_end", 23, "/ev/res", text("condition")),
        "write at 23: result ok, modeled condition"
    );
    assert_eq!(
        altered("binding_end", 23, "/shard", number(3)),
        "write at 23: 3 shard writes, modeled version 3"
    );
    assert!(
        altered("binding_end", 9, "/ev/key", text("volume"))
            .starts_with("read at 9: the operation reads Shard(")
    );
    assert_eq!(
        altered("binding_end", 15, "/ev/lookup", number(2)),
        "read at 17: the operation ended conflict"
    );
    assert_eq!(
        altered("binding_end", 7, "/ev/h", number(4)),
        "begin at 7: no host 4"
    );
    assert_eq!(
        altered("binding_end", 27, "/procs/#map/1/1/wit", number(2)),
        "write at 27: result ok 3, modeled ok 2"
    );
    // other_writers_proposals: a second instance is refused at state 1, and the first instance of host 3's
    // live attach is admitted in the write that ends it at state 5.
    assert_eq!(
        altered("other_writers_proposals", 1, "/ev/res", text("admitted")),
        "bind at 1: proposal refused, modeled admitted"
    );
    assert_eq!(
        altered("other_writers_proposals", 5, "/ev/res", text("refused")),
        "bind at 5: proposal admitted, modeled refused"
    );
    assert_eq!(
        altered("other_writers_proposals", 5, "/ev/kind", text("detach")),
        "event kind"
    );
    assert_eq!(
        altered("other_writers_proposals", 5, "/ev/seq", number(9)),
        "bind at 5: no entry 9"
    );
    assert_eq!(
        altered("other_writers_proposals", 5, "/ev/inst", number(9)),
        "event inst"
    );
    // gone_mark_meets_a_shared_instance: the witnessed instance, which host 2's ended entry binds, is refused
    // for host 3's live attach at state 3 and admitted at state 9, once the gone mark of state 8 has freed it.
    assert_eq!(
        altered(
            "gone_mark_meets_a_shared_instance",
            3,
            "/ev/res",
            text("admitted")
        ),
        "bind at 3: proposal refused, modeled admitted"
    );
    assert_eq!(
        altered(
            "gone_mark_meets_a_shared_instance",
            9,
            "/ev/res",
            text("refused")
        ),
        "bind at 9: proposal admitted, modeled refused"
    );
    assert_eq!(
        altered("binding_end", 1, "/ev/op", text("other")),
        "begin at 1: no operation other"
    );
    assert_eq!(
        altered("binding_end", 15, "/ev/lookup", number(7)),
        "begin at 15: no instance 7"
    );
    // racing_ends: process 0 begins at state 1 and reads at state 2, and process 1 begins at state 4.
    assert_eq!(
        altered("racing_ends", 4, "/ev/proc", number(0)),
        "begin at 4: the process already runs an operation"
    );
    assert_eq!(
        altered("racing_ends", 2, "/ev/proc", number(1)),
        "read at 2: the process runs no operation"
    );
    // unknown_outcomes_of_the_end: the held end of host 2 is delivered and commits at state 17.
    assert_eq!(
        altered(
            "unknown_outcomes_of_the_end",
            17,
            "/ev/res",
            text("refused")
        ),
        "deliver at 17: delivered committed, modeled refused"
    );
    let mut renamed: Value = serde_json::from_str(fixture("other_writers_proposals")).unwrap();
    renamed["states"][5]["mbt::actionTaken"] = "request".into();
    assert_eq!(
        replay(&renamed.to_string(), Driver::Faithful).unwrap_err(),
        "action 5: the event names another action"
    );
    let json = fixture("binding_end");
    let stale = json.replacen(r#""model_sha256":""#, r#""model_sha256":"0"#, 1);
    assert_eq!(
        replay(&stale, Driver::Faithful).unwrap_err(),
        "fixture model digest"
    );
    let mut trace: Value = serde_json::from_str(json).unwrap();
    trace["states"].as_array_mut().unwrap().pop();
    assert_eq!(
        replay(&trace.to_string(), Driver::Faithful).unwrap_err(),
        "fixture length"
    );
    let rooted = json.replacen(r#""root":"stuck""#, r#""root":"other""#, 1);
    assert_eq!(
        replay(&rooted, Driver::Faithful).unwrap_err(),
        "fixture root other"
    );
}

/// The committed fixture directory holds exactly the traces `FIXTURES` names, so a trace added to the directory
/// or lost from it fails here.
#[test]
fn the_fixture_list_names_every_committed_trace() {
    let directory = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("src/failover/endbind_replay_fixtures");
    let committed: BTreeSet<String> = std::fs::read_dir(directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().into_string().unwrap())
        .collect();
    let listed: BTreeSet<String> = FIXTURES
        .iter()
        .map(|(name, _)| format!("{name}.itf.json"))
        .collect();
    assert_eq!(committed, listed);
}
