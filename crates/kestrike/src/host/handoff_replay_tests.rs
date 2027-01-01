//! The replay maps the tenure model's outgoing transfer to the duties' inline lane. The lane writes during
//! submission and holds the completion for later adoption. A second replay takes the suffix model's drain that returns to
//! service through the duties' deadline and the owner's admission of a fill on each side of it.

use std::cell::RefCell;
use std::rc::Rc;

use serde_json::{Value, json};

use super::{
    Answer, Built, DOWN, Due, FILL_AFTER_RESUME, HELD_TURNS, LARGE, LARGE_FILL, LARGE_FILLED,
    LARGE_REFUSED, OUTAGE, OUTAGE_CAP_US, Outage, PASS_WALKS, Plant, TestDuties, holding,
    pass_idle, probed, record_of, requested_with, transfer_request, walk_a_pass, warm, with_cell,
    with_plant,
};
use crate::bind::fixture::ReplayScratch;
use crate::failover::planned::{Deadline, State as Stage};
use crate::failover::records::{Host, ShardRecord};
use crate::failover::report::{ExitStatus, Restart, Resume};
use crate::failover::serving::{Cause, State};
use crate::host::recover_tests::Identity;
use crate::host::serve::loop_tests::ROUND_US;
use crate::host::serve::tests::content;
use crate::host::{Exit, Rerun};
use crate::net::{DrainStage, Handoff};
use crate::replay_trace::{edited, fixtures, opened};
use crate::storage::FillPublishError;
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
    /// The drain asks for a pass of its own, which publishes the cut.
    OwnPass,
    /// The drain finds a publication of the tenure that serves its cut, and asks for no pass.
    Standing,
    /// The drain finds a pass of the tenure under way and adopts it. No trace is replayed on this road.
    Running,
}

/// The warm volume with no spare in its record, as the model's root has none.
fn unspared() -> super::Volume {
    let volume = warm();
    crate::failover::takeover::tests::rewrite(&volume.0, |record| ShardRecord {
        spare: None,
        ..record
    });
    volume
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
        if let Some(spare) = record.spare {
            return Err(format!("the record names a spare: {spare:?}"));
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
    /// The drain asked the capture for a pass of its own.
    asked: bool,
    mutations: Option<ShardRecord>,
    certified: Option<(ShardRecord, bool)>,
    submitted: Option<(Host, bool, ShardRecord)>,
}

fn replay(json: &str, answer: Answer, road: Road) -> Result<usize, String> {
    replay_over(unspared(), json, answer, road)
}

fn replay_over(
    volume: super::Volume,
    json: &str,
    answer: Answer,
    road: Road,
) -> Result<usize, String> {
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
                saw.asked |= turn.duties.roll_asks_start();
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
                    Road::OwnPass | Road::Running => at_open,
                    Road::Standing => published,
                };
                let deliver: super::Deliver = match road {
                    Road::Running => |_| LARGE_FILLED.get() == Some(true) && PASS_WALKS.get(),
                    _ => |_| LARGE_FILLED.get() == Some(true),
                };
                with_cell(&LARGE_FILL, Some((due, 40)), || {
                    requested_with(
                        (volume, transfer_request, deliver),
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
                            if road == Road::Running && LARGE_FILLED.get() == Some(true) {
                                walk_a_pass(duties);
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
        Road::OwnPass | Road::Running => named(&fills) == named(&initial),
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
    if saw.asked == (road == Road::Standing) {
        return Err(format!(
            "state 2: the drain asked for a pass: {}",
            saw.asked
        ));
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
    let ack = {
        let store = left.volume.0.0.borrow();
        let key = Key::Shard(left.record.shard);
        store.acknowledged(&key).contains(&store.commit_count(&key))
    };
    let ended = (ack, left.exit.clone(), left.status);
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
    // The fill of `LARGE` ends at the owner's publish, so the certified range on the media names it only where the next owner loads it.
    let mut held = super::super::step_tests::warm_objects();
    held.insert(LARGE, content(LARGE, 0x5a));
    let next = match commits {
        true => Identity::standby(),
        false => Identity::owner(),
    };
    super::target_tests::next_holds(next, &left, &held).map_err(|next| {
        format!("state {last}: the next owner lost an object of the cut: {next}")
    })?;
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
fn a_handoff_over_a_record_with_a_spare_or_over_a_pass_under_way_is_no_replay_of_the_trace() {
    let (_, json) = TRACES[0];
    let spared = replay_over(warm(), json, ANSWERS[0], Road::OwnPass).unwrap_err();
    assert!(spared.starts_with("the record names a spare"), "{spared}");
    let running = with_cell(&PASS_WALKS, false, || {
        replay(json, ANSWERS[0], Road::Running)
    });
    assert_eq!(
        running.unwrap_err(),
        "state 2: the drain asked for a pass: false",
        "the pass that the stop found under way names the checkpoint and the cut that the drain certifies"
    );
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

const RESUME: &str =
    include_str!("../storage/suffix_replay_fixtures/handoffResumeAdmitsFill.itf.json");

/// The first module of the suffix model, whose digest each of its traces records.
fn suffix_module() -> &'static [u8] {
    let file = include_str!("../../../../quint/suffix.qnt");
    let close = file
        .find("\n}\n")
        .expect("the model closes its first module");
    &file.as_bytes()[..close + "\n}\n".len()]
}

fn fills_stopped(duties: &TestDuties<'_>) -> bool {
    duties.planned_state() == Some(Stage::FillsStopped)
}

/// Replays the suffix model's drain that returns to service over the duties and their owner. The store falls silent
/// once fills stop, so the machine resumes on the first turn at or past the drain's deadline, which is the cap, below
/// the one the request asks for. One fill ends on each side of the resume, the first refused as closed. Each variable
/// of the model's record and tenure is held to its own value at state 0, since the fixture has others.
fn replay_resume(json: &str) -> Result<usize, String> {
    let trace = opened::<i64>(json, suffix_module(), "suffix")?;
    if trace.meta["recipe"] != json!(["stopFills", "resumeDrain", "fill(1, 1, false)"])
        || trace.states.len() != 4
    {
        return Err("fixture recipe".into());
    }
    let samples = Rc::new(RefCell::new([None::<(u64, (ShardRecord, u64))>; 3]));
    let observe = Rc::clone(&samples);
    let sample = move |turn: super::Turn<'_, '_>| {
        let resumed = super::super::roll_tests::resumed_reason();
        let serves = turn.owner.authority_report().state == State::Serving;
        let refused = LARGE_REFUSED.get() == Some(FillPublishError::Closed);
        let mut samples = observe.borrow_mut();
        let at = match turn.owner.draining() {
            // The first turn that serves behind the refused fill, whether the machine resumed by then or not.
            None if serves && (refused || resumed == Some(Resume::Deadline)) => 2,
            None if serves && resumed.is_none() && at_open(turn.duties) => 0,
            Some(DrainStage::Fills) if refused => 1,
            _ => return,
        };
        samples[at].get_or_insert_with(|| {
            let held = (record_of(turn.store), turn.owner.tenure().get());
            (turn.now, held)
        });
    };
    let drained = || {
        requested_with(
            (warm(), transfer_request, |_| true),
            Answer::Commit,
            Built::BOTH,
            Deadline::new(OUTAGE_CAP_US).unwrap(),
            |_| {},
            |_| {},
        )
    };
    let silent = Some((Stage::FillsStopped, Outage::Silent));
    let stopped: Due = fills_stopped;
    let left = probed(sample, || {
        with_cell(&DOWN, false, || {
            with_cell(&OUTAGE, silent, || {
                with_cell(&LARGE_FILL, Some((stopped, 40)), || {
                    with_cell(&FILL_AFTER_RESUME, true, drained)
                })
            })
        })
    });
    let var = |i: usize, name: &str| &trace.states[i][format!("suffixCase::suffix::{name}")];
    type Form = fn(&Value) -> bool;
    let recorded: [(&str, Form); 8] = [
        ("session", Value::is_u64),
        ("start", Value::is_u64),
        ("certified", Value::is_u64),
        ("reserved", Value::is_u64),
        ("chain", Value::is_array),
        ("cut", Value::is_u64),
        ("named", Value::is_boolean),
        ("base", |set| set["#set"].is_array()),
    ];
    if let Some((name, _)) = recorded.iter().find(|(name, form)| !form(var(0, name))) {
        return Err(format!("state 0: form of {name}"));
    }
    let samples = *samples.borrow();
    let turns = [
        ("serving", "no serving owner"),
        ("fillsStopped", "no fill refused"),
        ("serving", "no resume at the deadline"),
    ];
    for (i, (phase, unseen)) in turns.into_iter().enumerate() {
        let (_, held) = samples[i].ok_or_else(|| format!("state {i}: {unseen}"))?;
        if *var(i, "phase") != phase {
            return Err(format!("state {i}: phase"));
        }
        let moved = recorded
            .iter()
            .any(|(name, _)| var(i, name) != var(0, name));
        if moved || samples[0].is_none_or(|(_, first)| held != first) {
            return Err(format!("state {i}: record or tenure"));
        }
    }
    let due = left.received_at.map(|at| at + OUTAGE_CAP_US);
    let served = samples[2].map(|(at, _)| at);
    let timely = (due.zip(left.resumed_at))
        .is_some_and(|(due, at)| served == Some(at) && (due..due + ROUND_US).contains(&at));
    if !timely {
        return Err("state 2: turn of the resume".into());
    }
    let open = var(3, "open").as_array().map(Vec::as_slice);
    let filled = matches!(open, Some([record]) if record["kind"] == "ins");
    if left.filled != Some(filled) {
        return Err(format!("state 3: fill {:?}", left.filled));
    }
    if !left.admission_open {
        return Err("state 3: admission closed".into());
    }
    match left.status == Some(ExitStatus::Resumed(Resume::Deadline)) {
        true => Ok(3),
        false => Err(format!("state 3: exit status {:?}", left.status)),
    }
}

#[test]
fn a_drain_taken_back_to_service_replays_through_the_next_fill() {
    assert_eq!(replay_resume(RESUME), Ok(3));
}

#[test]
fn duties_that_withdraw_at_the_deadline_disagree_at_the_resume() {
    use super::super::roll_tests::{Plant, with_plant};
    let withdrawn = with_plant(Plant::DeadlineWithdraws, || replay_resume(RESUME));
    let error = "state 2: no resume at the deadline";
    assert_eq!(withdrawn.unwrap_err(), error);
}

#[test]
fn an_altered_resume_trace_fails_at_the_state_and_the_component_it_changes() {
    for (error, i, name, value) in [
        ("state 0: phase", 0, "phase", json!("lost")),
        ("state 1: phase", 1, "phase", json!("serving")),
        ("state 2: phase", 2, "phase", json!("fillsStopped")),
        ("state 2: record or tenure", 2, "session", json!(4)),
        ("state 1: record or tenure", 1, "start", json!(1)),
        ("state 1: record or tenure", 1, "certified", json!(1)),
        ("state 1: record or tenure", 1, "reserved", json!(4)),
        ("state 1: record or tenure", 1, "chain", json!([{}])),
        ("state 2: record or tenure", 2, "cut", json!(1)),
        ("state 2: record or tenure", 2, "named", json!(false)),
        ("state 2: record or tenure", 2, "base", json!([])),
        ("state 3: fill Some(true)", 3, "open", json!([])),
    ] {
        let altered = edited(RESUME, |trace| {
            trace["states"][i][format!("suffixCase::suffix::{name}")] = value;
        });
        assert_eq!(replay_resume(&altered).unwrap_err(), error);
    }
    let absent = edited(RESUME, |trace| {
        for i in 0..3 {
            trace["states"][i]["suffixCase::suffix::cut"] = Value::Null;
        }
    });
    assert_eq!(replay_resume(&absent).unwrap_err(), "state 0: form of cut");
}
