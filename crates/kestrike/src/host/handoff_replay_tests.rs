//! The replay maps the tenure model's outgoing transfer to the duties' inline lane. The lane writes during
//! submission and holds the completion for later adoption.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::{
    Answer, Built, Due, HELD_TURNS, LARGE_FILL, LARGE_FILLED, Plant, TestDuties, holding,
    pass_idle, probed, record_of, requested_with, transfer_request, warm, with_cell, with_plant,
};
use crate::bind::fixture::ReplayScratch;
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::{ExitStatus, Restart};
use crate::failover::serving::{Cause, State};
use crate::host::{Exit, Rerun};
use crate::net::{DrainStage, Handoff};
use crate::replay_trace::{edited, fixtures, opened};
use crate::storage::store::Key;

const MODEL: &[u8] = include_bytes!("../../../../quint/tenure.qnt");
const TRACES: [(&str, &str); 3] = fixtures![
    "handoff_replay_fixtures";
    "handoffAcknowledged", "handoffUnknownCommitted", "handoffUnknownUncommitted",
];
const ANSWERS: [Answer; 3] = [
    Answer::Commit,
    Answer::Unknown { commit: true },
    Answer::Unknown { commit: false },
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Road {
    OwnPass,
    Standing,
}

fn at_open(duties: &TestDuties<'_>) -> bool {
    duties.open() == super::super::Open::Opened
}

fn published(duties: &TestDuties<'_>) -> bool {
    let passes = duties.capture.as_ref().map(|capture| capture.published);
    at_open(duties) && pass_idle(duties) && passes.is_some_and(|passes| passes > 0)
}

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
    submitted: Option<(Host, bool, ShardRecord)>,
}

fn replay(json: &str, answer: Answer, road: Road) -> Result<usize, String> {
    let (reply, commits) = match answer {
        Answer::Commit => ("transferReply", true),
        Answer::Unknown { commit } => ("transferTimeout", commit),
        other => return Err(format!("no trace answers {other:?}")),
    };
    let trace = opened::<u64>(json, MODEL, "tenure")?;
    let mut recipe = vec!["planDrain(1)".to_owned(), "transferStart(1)".into()];
    recipe.extend(commits.then(|| "decideAny".into()));
    recipe.push(format!("{reply}(1)"));
    let last = recipe.len();
    if trace.meta["recipe"] != json!(recipe)
        || trace.meta["root"] != "serving"
        || trace.states.len() != last + 1
    {
        return Err("fixture recipe".into());
    }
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
                    saw.submitted.get_or_insert((target, closed, record));
                }
            },
            || {
                let due: Due = match road {
                    Road::OwnPass => at_open,
                    Road::Standing => published,
                };
                with_cell(&LARGE_FILL, Some((due, 40)), || {
                    requested_with(
                        (warm(), transfer_request, |_| {
                            LARGE_FILLED.get() == Some(true)
                        }),
                        answer,
                        Built::BOTH,
                        super::super::roll_tests::deadline(),
                        |_| {},
                        |duties| {
                            let duties = duties.as_mut().unwrap();
                            let owes = road == Road::Standing && !published(duties);
                            if owes && at_open(duties) && pass_idle(duties) {
                                duties.owe_publication();
                            }
                        },
                    )
                })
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
    let fills = saw.fills.ok_or("state 1: fills never stopped")?;
    compare(1, "planDrain", "draining", fills)?;
    let mutations = saw.mutations.ok_or("state 2: mutations never stopped")?;
    let (certified, settled) = saw
        .certified
        .ok_or("state 2: no certify after mutation stop")?;
    let named = |record: &ShardRecord| (record.checkpoint, record.cut);
    let own = certified.ancestry.as_slice().last();
    let own = own.ok_or("state 2: no suffix of the tenure")?;
    let taken = match road {
        Road::OwnPass => named(&fills) == named(&initial),
        Road::Standing => named(&fills) == named(&certified) && own.certified > certified.cut,
    };
    if !settled
        || !taken
        || certified.cut <= initial.cut
        || certified.checkpoint.map(|named| named.session) != Some(own.session)
        || named(&certified) != named(&mutations)
    {
        return Err("state 2: certify did not settle the exit's cut".into());
    }
    let (target, closed, outstanding) = saw
        .submitted
        .ok_or("state 2: no withdrawn transfer outstanding")?;
    if !closed || left.held != (HELD_TURNS, true) {
        return Err("state 2: transfer was not outstanding after withdrawal".into());
    }
    if var(&trace.states[2], "pending")["#set"][0]["to"] != lens.host(target)? {
        return Err("state 2: pending target".into());
    }
    compare(2, "transferStart", "transferring", certified)?;
    let decided = match commits {
        true => ShardRecord {
            owner: target,
            attempts: outstanding.attempts,
            standby: None,
            ..certified
        },
        false => certified,
    };
    if outstanding != decided {
        return Err("state 3: the record under the held reply".into());
    }
    if commits {
        compare(3, "decide", "transferring", outstanding)?;
    }
    if left.record != outstanding {
        return Err(format!("state {last}: the record moved with the reply"));
    }
    let store = left.volume.0.0.borrow();
    let key = Key::Shard(left.record.shard);
    let ack = store.acknowledged(&key).contains(&store.commit_count(&key));
    let ended = (ack, left.exit, left.status);
    let unknown = Restart::TransferUnknown;
    let (expected, phase) = match answer {
        Answer::Commit => (
            (true, Exit::Stopped, Some(ExitStatus::Exited)),
            "transferred",
        ),
        _ if commits => (
            (false, Exit::Deposed, Some(ExitStatus::Exited)),
            "transferUnknown",
        ),
        _ => (
            (
                true,
                Exit::Rerun(Rerun::Planned),
                Some(ExitStatus::Restarting(unknown)),
            ),
            "transferUnknown",
        ),
    };
    if ended != expected {
        return Err(format!("state {last}: reply and exit: {ended:?}"));
    }
    compare(last, reply, phase, left.record)?;
    if (left.commands_after, left.medium_after, left.sends_after) != (Some(0), Some(0), Some(0)) {
        return Err(format!(
            "state {last}: the withdrawn owner emitted after transfer"
        ));
    }
    Ok(last)
}

#[test]
fn planned_handoff_replays_through_the_transfer_reply() {
    for ((name, json), answer) in TRACES.into_iter().zip(ANSWERS) {
        for road in [Road::OwnPass, Road::Standing] {
            replay(json, answer, road).unwrap_or_else(|error| panic!("{name}, {road:?}: {error}"));
        }
    }
}

#[test]
fn a_transfer_submitted_while_serving_disagrees_at_submission() {
    let (_, json) = TRACES[0];
    for road in [Road::OwnPass, Road::Standing] {
        let planted = || replay(json, ANSWERS[0], road);
        let failed = with_plant(Plant::EmitAfterTransfer, planted).unwrap_err();
        assert_eq!(failed, "state 2: no withdrawn transfer outstanding");
    }
}

#[test]
fn an_altered_handoff_trace_fails_at_the_state_and_the_component_it_changes() {
    fn set(trace: &mut Value, i: usize, name: &str, field: &str, value: Value) {
        let state = &mut trace["states"][i][format!("coreCase::tenure::{name}")];
        let holder = match name {
            "pending" => &mut state["#set"][0],
            _ => state,
        };
        assert!(holder[field].is_string() || holder[field].is_object());
        holder[field] = value;
    }
    let rows = [
        (0, "state 1: record", (1, "rec", "standby", json!(""))),
        (
            0,
            "state 2: pending target",
            (2, "pending", "to", json!("h1")),
        ),
        (0, "state 3: record", (3, "rec", "owner", json!("h1"))),
        (
            1,
            "state 4: record",
            (4, "rec", "e", json!({"#bigint": "1"})),
        ),
        (2, "state 3: record", (3, "rec", "owner", json!("h2"))),
    ];
    for (at, error, (i, name, field, value)) in rows {
        let (fixture, json) = TRACES[at];
        let altered = edited(json, |trace| set(trace, i, name, field, value));
        assert_eq!(
            replay(&altered, ANSWERS[at], Road::OwnPass).unwrap_err(),
            error,
            "{fixture}"
        );
    }
}

#[test]
#[ignore = "generated handoff traces; the quint lane runs it with Quint on PATH"]
fn generated_handoff_traces_replay() {
    let arguments = ["--handoff", "--timeout", "0"];
    let traces = ReplayScratch::tool("handoff", "tenure_fixtures", &arguments);
    let mut actions = 0;
    for ((name, committed), answer) in TRACES.into_iter().zip(ANSWERS) {
        let generated = traces.trace(name);
        assert_eq!(
            generated, committed,
            "{name}: the committed trace differs from the model's"
        );
        actions += replay(&generated, answer, Road::OwnPass)
            .unwrap_or_else(|error| panic!("{name}: {error}"));
    }
    println!(
        "core replay: traces={} actions={actions} agreement=all",
        TRACES.len()
    );
}
