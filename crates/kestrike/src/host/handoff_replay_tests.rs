//! The replay maps the tenure model's outgoing transfer to the duties' inline lane. The lane writes during
//! submission and holds the completion for later adoption.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::{
    Answer, HELD_TURNS, Plant, at_open, holding, probed, record_of, requested, transfer_request,
    warm, with_plant,
};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::ExitStatus;
use crate::failover::serving::{Cause, State};
use crate::host::Exit;
use crate::net::{DrainStage, Handoff};
use crate::replay_trace::{fixtures, opened};
use crate::storage::store::Key;

const MODEL: &[u8] = include_bytes!("../../../../quint/tenure.qnt");
const TRACES: [(&str, &str); 2] = fixtures![
    "handoff_replay_fixtures";
    "handoffAcknowledged", "handoffUnknownCommitted",
];

fn var<'a>(state: &'a Value, name: &str) -> &'a Value {
    &state[format!("coreCase::tenure::{name}")]
}

struct Lens {
    initial: ShardRecord,
    standby: Host,
}

impl Lens {
    fn host(&self, host: Host) -> Result<&'static str, String> {
        if host == self.initial.owner {
            Ok("h1")
        } else if host == self.standby {
            Ok("h2")
        } else {
            Err(format!("unexpected host: {host:?}"))
        }
    }

    fn record(&self, record: &ShardRecord) -> Result<Value, String> {
        if record.generation != self.initial.generation || record.active != self.initial.active {
            return Err("transfer changed the active volume or generation".into());
        }
        let attempts = record
            .attempts
            .checked_sub(self.initial.attempts)
            .ok_or("attempts regressed")?;
        let standby = record
            .standby
            .map(|host| self.host(host))
            .transpose()?
            .unwrap_or("");
        Ok(
            json!({"owner": self.host(record.owner)?, "standby": standby, "e": u64::from(attempts) + 1,
                  "g": 1, "active": "v1", "spare": "", "spareHost": ""}),
        )
    }
}

#[derive(Default)]
struct Samples {
    active: Option<ShardRecord>,
    fills: Option<ShardRecord>,
    mutations: Option<ShardRecord>,
    certified: Option<(ShardRecord, bool)>,
    submitted: Option<(Host, bool)>,
}

fn replay(json: &str, unknown: bool) -> Result<(), String> {
    let reply = if unknown {
        "transferTimeout"
    } else {
        "transferReply"
    };
    let trace = opened::<u64>(json, MODEL, "tenure")?;
    let recipe = [
        "planDrain(1)",
        "transferStart(1)",
        "decideAny",
        if unknown {
            "transferTimeout(1)"
        } else {
            "transferReply(1)"
        },
    ];
    if trace.meta["recipe"] != json!(recipe)
        || trace.meta["root"] != "serving"
        || trace.states.len() != 5
    {
        return Err("fixture recipe".into());
    }
    let answer = if unknown {
        Answer::Unknown { commit: true }
    } else {
        Answer::Commit
    };
    let samples = Rc::new(RefCell::new(Samples::default()));
    let observe = Rc::clone(&samples);
    let left = holding(HELD_TURNS, || {
        probed(
            move |turn| {
                let mut saw = observe.borrow_mut();
                let record = record_of(turn.store);
                let authority = turn.owner.authority_report();
                match turn.owner.draining() {
                    None if authority.state == State::Serving
                        && turn.duties.open() == super::super::Open::Opened =>
                    {
                        saw.active.get_or_insert(record);
                    }
                    Some(DrainStage::Fills) => {
                        saw.fills.get_or_insert(record);
                    }
                    Some(DrainStage::Mutations) => {
                        saw.mutations.get_or_insert(record);
                    }
                    _ => {}
                }
                if turn.duties.roll_certifying() {
                    let settled = super::super::step_tests::settled_end(turn.owner.storage());
                    let certified = record
                        .ancestry
                        .as_slice()
                        .last()
                        .map(|suffix| suffix.certified);
                    let valid = turn.owner.draining() == Some(DrainStage::Mutations)
                        && settled.is_some()
                        && settled == certified;
                    saw.certified.get_or_insert((record, valid));
                }
                if let Some(Handoff::Outstanding { target }) = turn.owner.transfer() {
                    let closed = authority.withdrawal == Some(Cause::Planned)
                        && turn.owner.blockers().is_none_or(|held| !held.open);
                    saw.submitted.get_or_insert((target, closed));
                }
            },
            || {
                requested(
                    (warm(), transfer_request, at_open),
                    answer,
                    super::super::roll_tests::deadline(),
                    |_| {},
                )
            },
        )
    });
    let saw = samples.borrow();
    let initial = saw.active.ok_or("state 0: no serving owner")?;
    let standby = initial.standby.ok_or("state 0: no standby")?;
    let lens = Lens { initial, standby };
    let compare = |i: usize, act: &str, phase: &str, record: ShardRecord| -> Result<(), String> {
        let state = &trace.states[i];
        if var(state, "ev")["act"] != act || var(state, "procs")["#map"][0][1]["phase"] != phase {
            return Err(format!("state {i}: action or phase"));
        }
        if var(state, "rec") != &lens.record(&record)? {
            return Err(format!("state {i}: record"));
        }
        Ok(())
    };
    compare(0, "init", "active", initial)?;
    compare(
        1,
        "planDrain",
        "draining",
        saw.fills.ok_or("state 1: fills never stopped")?,
    )?;
    let published = saw.mutations.ok_or("state 2: mutations never stopped")?;
    let (certified, settled) = saw
        .certified
        .ok_or("state 2: no certify after mutation stop")?;
    if !settled
        || certified.checkpoint == initial.checkpoint
        || (certified.checkpoint, certified.cut) != (published.checkpoint, published.cut)
    {
        return Err("state 2: certify did not settle the drain's published cut".into());
    }
    let (target, closed) = saw
        .submitted
        .ok_or("state 2: no withdrawn transfer outstanding")?;
    let pending = &var(&trace.states[2], "pending")["#set"];
    if !closed || left.held != (HELD_TURNS, true) || pending[0]["to"] != lens.host(target)? {
        return Err("state 2: transfer was not outstanding after withdrawal".into());
    }
    compare(2, "transferStart", "transferring", certified)?;
    compare(3, "decide", "transferring", left.record)?;
    if left.record
        != (ShardRecord {
            owner: target,
            attempts: left.record.attempts,
            standby: None,
            ..certified
        })
    {
        return Err("state 3: transfer changed the certified record's recovery fields".into());
    }
    let store = left.volume.0.0.borrow();
    let key = Key::Shard(left.record.shard);
    let ack = store.acknowledged(&key).contains(&store.commit_count(&key));
    let phase = match (ack, left.exit, left.status) {
        (true, Exit::Stopped, Some(ExitStatus::Exited)) => "transferred",
        (false, Exit::Deposed, Some(ExitStatus::Exited)) => "transferUnknown",
        other => return Err(format!("state 4: reply and exit: {other:?}")),
    };
    compare(4, reply, phase, left.record)?;
    if (left.commands_after, left.medium_after, left.sends_after) != (Some(0), Some(0), Some(0)) {
        return Err("state 4: the withdrawn owner emitted after transfer".into());
    }
    Ok(())
}

#[test]
fn planned_handoff_replays_through_the_transfer_reply() {
    for (name, json) in TRACES {
        replay(json, name == "handoffUnknownCommitted")
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
}

#[test]
fn a_transfer_submitted_while_serving_disagrees_at_submission() {
    let (_, json) = TRACES[0];
    let failed = with_plant(Plant::EmitAfterTransfer, || replay(json, false)).unwrap_err();
    assert_eq!(failed, "state 2: no withdrawn transfer outstanding");
}
