//! Capture staging and a queued Publish proceed when the device is available; latched device loss blocks both.

use super::capture::Pass;
use super::capture_tests::capturing_on;
use crate::failover::records::{NamedCheckpoint, Record, ShardRecord};
use crate::host::lane::Done;
use crate::host::serve::loop_tests::{Stage, read_held, staged_over};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, Rerun};
use crate::storage::checkpoint::{
    Checkpoint, Cut, PossiblyNamed, StagedCheckpoint, UNIT_LEN, WriteRefused,
};
use crate::storage::device::sim::QuiesceMode;
use crate::storage::gate_fixture::{Latching, OwnerClock, Strategy};
use crate::storage::store::Key;
use crate::storage::store::sim::{Counting, MemLog, Requests, Shared};
use crate::storage::store_tests::shard;
use crate::storage::test_platform::TestPlatform;
use crate::storage::warm_sim::layout;
use crate::storage::{
    Encode, EngineBudget, Leftovers, LossWord, PARK_RECOVERY, QuiesceProgress, Quiesced,
    UnitRefused,
};
use std::cell::Cell;
use std::rc::Rc;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Staging {
    UnitWrite,
    UnitRead,
    Encode,
    Discard,
}

const STAGINGS: [Staging; 4] = [
    Staging::UnitWrite,
    Staging::UnitRead,
    Staging::Encode,
    Staging::Discard,
];

type Granted = Result<bool, String>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Loss {
    Unlatched,
    BeforeTheCall,
    AtReading(usize),
}

fn staging(call: Staging, loss: Loss) -> Result<(bool, usize), String> {
    crate::storage::warm_sim::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let control = stage.rounds.control.clone();
            let now = stage.rounds.now.clone();
            let owner = stage
                .owner
                .as_mut()
                .ok_or("premise: the stage holds its owner")?;
            let tenure = (owner.tenure().shard(), owner.tenure().get());
            let checkpoint = Checkpoint {
                shard: tenure.0,
                session: tenure.1,
                capture: 1,
            };
            let mut possible = PossiblyNamed::new(tenure, layout(), None);
            let mut staged = StagedCheckpoint::reserved_at(
                &mut possible,
                checkpoint,
                1,
                vec![Box::new([0; UNIT_LEN])],
            );
            let mut cut = Cut::new();
            cut.save(Vec::new().into());
            let mut other = PossiblyNamed::new(tenure, layout(), None);
            let reservation = (other.reserve_stage(checkpoint, &cut)).map_err(|refusal| {
                format!("premise: an empty cut reserves a stage: {refusal:?}")
            })?;
            let readings = Rc::new(Cell::new(0));
            let at = match loss {
                Loss::AtReading(at) => at,
                Loss::Unlatched | Loss::BeforeTheCall => usize::MAX,
            };
            owner.set_serving_clock(Box::new(Latching {
                inner: Box::new(OwnerClock {
                    strategy: Strategy::Honest {
                        offset_us: 0,
                        error_us: 0,
                    },
                    now: Rc::clone(&now),
                }),
                control: control.clone(),
                armed: Rc::new(Cell::new(Some((0, at)))),
                readings: Rc::clone(&readings),
            }));
            if loss == Loss::BeforeTheCall {
                control.set_gone();
            }
            let unit = |refused: Result<(), UnitRefused>| match refused {
                Ok(()) => Ok(true),
                Err(UnitRefused::Unadmitted) => Ok(false),
                Err(refusal) => Err(format!("{call:?} refuses {refusal:?}, not Unadmitted")),
            };
            let granted = match call {
                Staging::UnitWrite => unit(owner.stage_unit_write(&possible, &mut staged, 0)),
                Staging::UnitRead => unit(owner.stage_unit_read(&possible, (1, 0))),
                Staging::Encode => {
                    let encode = Encode {
                        reservation,
                        cut,
                        input: 0,
                        budget: EngineBudget::unlimited(),
                        kept: Vec::new(),
                    };
                    let queued = format!("{encode:?}");
                    match owner.encode(encode) {
                        Ok(()) => Ok(true),
                        Err(returned) if format!("{returned:?}") == queued => Ok(false),
                        Err(returned) => Err(format!(
                            "a refused encode returns its job as queued: {returned:?}"
                        )),
                    }
                }
                Staging::Discard => {
                    PARK_RECOVERY.with(|park| park.set(true));
                    let taken = owner.discard(Leftovers {
                        saved: Vec::new(),
                        units: vec![Box::new([0; UNIT_LEN])],
                    });
                    let held = !owner.discarded();
                    owner.release_parked();
                    PARK_RECOVERY.with(|park| park.set(false));
                    match (taken, held, owner.discarded()) {
                        (true, true, true) => Ok(true),
                        (false, false, true) => Ok(false),
                        found => Err(format!(
                            "an accepted discard dispatches a job the parked pool holds until its release, and a \
                             refused one dispatches none: (taken, held, done after release) = {found:?}"
                        )),
                    }
                }
            };
            let taken = readings.get();
            let unit_call = matches!(call, Staging::UnitWrite | Staging::UnitRead);
            if granted == Ok(false) && unit_call {
                owner.poll(now.get());
                if let Some(done) = owner.take_unit_for(&mut staged) {
                    return Err(format!(
                        "{call:?}: a refused unit call stages no command, so the lost owner's poll ends none: \
                         {done:?}"
                    ));
                }
            }
            staged.abandon(&mut possible);
            let quarantined = possible.quarantined().contains(&1);
            if call == Staging::UnitWrite
                && granted
                    .as_ref()
                    .is_ok_and(|admitted| quarantined != *admitted)
            {
                return Err(format!(
                    "a staged unit write quarantines its slot at abandon, and a refused one leaves it free: \
                     admitted {granted:?}, quarantined {quarantined}"
                ));
            }
            granted.map(|admitted| (admitted, taken))
        })
    })
}

type CountedDuties<'w> = super::Duties<'w, Counting<Shared>, MemLog, TestPlatform>;

struct Queued {
    set: String,
    stage: String,
    slot: u32,
    carried: NamedCheckpoint,
    earlier: Option<u32>,
}

fn publish_snapshot(
    duties: &mut CountedDuties<'_>,
    fault: Fault,
    unsettled: bool,
    units: u32,
) -> Option<Queued> {
    let publish = duties.lane.inline_mut().deferred().next()?;
    if publish.loss.as_ref().map(LossWord::is_lost) != Some(false) {
        return None;
    }
    if fault == Fault::Wordless {
        publish.loss = None;
    }
    let mut earlier = None;
    if unsettled {
        let slot = (0..publish.possible.layout().slots).find(|slot| {
            *slot != publish.staged.slot()
                && !publish.possible.contains(*slot)
                && !publish.possible.quarantined().contains(slot)
        })?;
        let _ = publish.possible.submit(Some(slot));
        earlier = Some(slot);
    }
    Some(Queued {
        set: format!("{:?}", publish.possible),
        stage: format!("{:?}", publish.staged),
        slot: publish.staged.slot(),
        carried: NamedCheckpoint {
            slot: publish.staged.slot(),
            session: publish.cut.tenure().1,
            capture: publish.cut.counter(),
            units,
        },
        earlier,
    })
}

fn named_by_the_store(store: &Shared) -> Option<NamedCheckpoint> {
    let store = store.0.borrow();
    let item = store.current(&Key::Shard(shard()))?;
    ShardRecord::decode(&item.value).ok()?.checkpoint
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Running,
    Wordless,
    Gone,
    ResetStop,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Completion {
    Polled,
    Adopted,
    AdoptedOverUnsettled,
}

const COMPLETIONS: [Completion; 3] = [
    Completion::Polled,
    Completion::Adopted,
    Completion::AdoptedOverUnsettled,
];

fn lane(fault: Fault, completion: Completion) -> Granted {
    crate::storage::warm_sim::inline(|| lane_inline(fault, completion))
}

fn lane_inline(fault: Fault, completion: Completion) -> Granted {
    staged_over(warm_volume_certified(0), |mut stage: Stage<'_>| {
        let lane_requests = Requests::default();
        let counted = Counting {
            store: stage.store.clone(),
            requests: lane_requests.clone(),
        };
        let mut duties = capturing_on(&stage, counted, MemLog::default());
        duties.lane.inline_mut().defer();
        let store = stage.store.clone();
        let control = stage.rounds.control.clone();
        let requests = || {
            let (reads, writes) = lane_requests.seen();
            reads + writes
        };
        let commits = || {
            let store = store.0.borrow();
            (store.keys().map(|key| store.commit_count(key))).sum::<usize>()
        };
        let mut granted = Err("premise: the pass queues its Publish".to_owned());
        let hold = Cell::new(false);
        let mut sent = None;
        let (served, _) = stage.serve_until(
            |rounds, _, _| {
                if hold.get() {
                    let _ = read_held(rounds, &mut sent);
                }
            },
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref()?;
                if !matches!(capture.pass, Pass::Publishing { .. }) {
                    while duties.lane.inline_mut().release_deferred() {}
                    return exit;
                }
                let here = std::thread::current().name().map(str::to_owned);
                if capture.encoded_on != here {
                    granted = Err(format!(
                        "premise: the encode runs on the test thread: {:?}",
                        capture.encoded_on
                    ));
                    return Some(Exit::Stopped);
                }
                let abandoned = capture.abandoned;
                let units = capture.kept.len() as u32;
                if fault == Fault::ResetStop && control.pending() == 0 {
                    hold.set(true);
                    return exit;
                }
                let unsettled = completion != Completion::Adopted;
                let Some(queued) = publish_snapshot(&mut duties, fault, unsettled, units) else {
                    granted = Err(
                        "premise: the Publish waits deferred on the lane with a handle that reads no loss, and its \
                         set holds a slot free for an earlier write"
                            .into(),
                    );
                    return Some(Exit::Stopped);
                };
                let before = requests();
                let committed = commits();
                let prior = named_by_the_store(&store);
                if prior == Some(queued.carried) {
                    granted = Err(format!(
                        "premise: the store's record names another checkpoint than the queued Publish carries: \
                         {prior:?}"
                    ));
                    return Some(Exit::Stopped);
                }
                match fault {
                    Fault::Running | Fault::Wordless => {}
                    Fault::Gone => control.set_gone(),
                    Fault::ResetStop => {
                        control.set_quiesce(QuiesceMode::Reset);
                        // The owner's stop first waits for its open commands' terminals, which this device
                        // never gives, and asks the driver's stop at the bound of that wait, which the
                        // platform's clock counts.
                        let bound_us = crate::host::serve::STOP_WAIT_US;
                        let set_clock = crate::storage::owner_fixture::set_clock;
                        set_clock(owner.storage(), &[Some(now * 1_000)]);
                        let waiting = owner.close(now);
                        set_clock(owner.storage(), &[Some((now + bound_us) * 1_000)]);
                        let stopped = owner.close(now + bound_us);
                        if stopped != QuiesceProgress::Quiesced(Quiesced::DeviceStopped) {
                            granted = Err(format!(
                                "premise: the close proves the device's reset stop behind its wait: {waiting:?}, \
                                 then {stopped:?}"
                            ));
                            return Some(Exit::Stopped);
                        }
                    }
                }
                let carried = (duties.lane.inline_mut().deferred().next())
                    .map(|publish| publish.loss.as_ref().map(LossWord::is_lost));
                let reads = match fault {
                    Fault::Wordless => None,
                    Fault::Running => Some(false),
                    Fault::Gone | Fault::ResetStop => Some(true),
                };
                if carried != Some(reads) {
                    granted = Err(format!(
                        "the handle the queued Publish carries, taken before the event and read before any other \
                         loss read, reads {reads:?}: {carried:?}"
                    ));
                    return Some(Exit::Stopped);
                }
                if fault == Fault::ResetStop
                    && !owner.loss_word().is_some_and(|word| word.is_lost())
                {
                    granted = Err(
                        "the stopped owner's table forwards the simulated device's handle, which reads the flag \
                         its reset stored"
                            .into(),
                    );
                    return Some(Exit::Stopped);
                }
                let mut earlier = None;
                if completion == Completion::AdoptedOverUnsettled {
                    let named = (duties.read.as_ref()).and_then(|read| read.value().checkpoint);
                    let (Some(named), Some(slot)) = (named, queued.earlier) else {
                        granted = Err("premise: the duties' read names a checkpoint".into());
                        return Some(Exit::Stopped);
                    };
                    let submitted = NamedCheckpoint {
                        slot,
                        capture: named.capture + 1,
                        ..named
                    };
                    earlier = Some((Some(named), vec![submitted]));
                    duties.unsettled = Some(super::Unsettled {
                        prior: Some(named),
                        submitted: vec![submitted],
                    });
                }
                duties.lane.inline_mut().release_deferred();
                let issued = requests() - before;
                let commit = commits() - committed;
                let record = named_by_the_store(&store);
                if completion != Completion::Polled {
                    let adopted = duties.turn(owner, now);
                    // The turn that adopts a committed Publish submits a suffix step, which carries the set; the turn
                    // that adopts the step's completion returns the set to the owner thread.
                    let stepping = duties.stepping && duties.lane.inline_mut().release_deferred();
                    let adopted = match stepping {
                        true => adopted.or(duties.turn(owner, now)),
                        false => adopted,
                    };
                    let capture = duties.capture.as_ref()?;
                    let unsettled = (duties.unsettled.as_ref())
                        .map(|unsettled| (unsettled.prior, unsettled.submitted.clone()));
                    let held = match (&duties.possible, queued.earlier) {
                        (super::Set::Here(possible), Some(slot)) => Some(possible.contains(slot)),
                        _ => None,
                    };
                    let stage = match &duties.possible {
                        super::Set::Here(possible) => Some((
                            possible.contains(queued.slot),
                            possible.quarantined().contains(&queued.slot),
                        )),
                        _ => None,
                    };
                    let read = (duties.read.as_ref()).map(|read| read.value().checkpoint);
                    let store_side = (
                        issued,
                        requests() - before,
                        commit,
                        record,
                        held,
                        read,
                        stage,
                    );
                    granted = match (
                        capture.refusal,
                        capture.abandoned - abandoned,
                        unsettled,
                        adopted,
                    ) {
                        (None, 0, None, None)
                            if issued > 0
                                && commit == 1
                                && record == Some(queued.carried)
                                && read == Some(Some(queued.carried))
                                && stage == Some((true, false))
                                && held == queued.earlier.map(|_| false) =>
                        {
                            Ok(true)
                        }
                        (Some(WriteRefused::Lost), 1, kept, None)
                            if kept == earlier
                                && store_side
                                    == (
                                        0,
                                        0,
                                        0,
                                        prior,
                                        queued.earlier.map(|_| true),
                                        Some(prior),
                                        Some((false, true)),
                                    ) =>
                        {
                            Ok(false)
                        }
                        found => Err(format!(
                            "the owner's turn adopts the Publish as committed, the store's record naming the \
                             checkpoint it carried ({:?}) and every earlier write settled, or as refused Lost with \
                             no request of the lane's client on any key at its release or through the adoption \
                             turn, no commit, the record as it was ({prior:?}), the unsettled writes as they were \
                             ({earlier:?}), the set still holding the earlier write's slot and no withdrawal: \
                             (refusal, abandoned, unsettled, exit) = {found:?}, (requests at the release, \
                             requests through the turn, commits, record, set holds the earlier slot, the checkpoint the duties' \
                             read names, the set (holds, quarantines) the stage's slot: named behind a commit, \
                             quarantined behind a refusal) = {store_side:?}",
                            queued.carried
                        )),
                    };
                    return Some(Exit::Stopped);
                }
                granted = match duties.lane.poll() {
                    Some(Done::Publish {
                        possible,
                        staged,
                        published,
                    }) => {
                        let kept =
                            (format!("{possible:?}"), format!("{staged:?}")) == (queued.set, queued.stage);
                        let named = (published.as_ref().ok()).map(|read| read.value().checkpoint);
                        match (published, issued, kept, commit) {
                            (Ok(_), 1.., _, 1)
                                if named == Some(record) && record == Some(queued.carried) =>
                            {
                                Ok(true)
                            }
                            (Err(WriteRefused::Lost), 0, true, 0) if record == prior => Ok(false),
                            found => Err(format!(
                                "the Publish commits a record that names the checkpoint it carried ({:?}), or \
                                 refuses Lost with no request of the lane's client on any key, no commit, the \
                                 record as it was ({prior:?}) and its set, the earlier write's slot in it, and its \
                                 stage as queued: (result, requests, kept, commits) = {found:?}, the store's \
                                 record names {record:?}",
                                queued.carried
                            )),
                        }
                    }
                    other => Err(format!("the release lands the Publish: {other:?}")),
                };
                Some(Exit::Stopped)
            },
        );
        let ended = match fault {
            Fault::Gone => Exit::Rerun(Rerun::ControllerEvent),
            Fault::Running | Fault::Wordless | Fault::ResetStop => Exit::Stopped,
        };
        let granted =
            granted.map_err(|row| format!("{row} (the tenure ended {:?})", served.exit))?;
        if served.exit != ended {
            return Err(format!(
                "the tenure ends {ended:?}, the latched loss by its controller-event rerun: {:?}",
                served.exit
            ));
        }
        Ok(granted)
    })
}

#[test]
fn staging_and_a_queued_publish_refuse_behind_a_latched_device_loss_and_proceed_with_none() {
    let mut departures = Vec::new();
    for call in STAGINGS {
        let readings = match staging(call, Loss::Unlatched) {
            Ok((true, readings)) => readings,
            found => {
                departures.push(format!(
                    "control {call:?}: admitted with no loss: {found:?}"
                ));
                continue;
            }
        };
        match staging(call, Loss::BeforeTheCall) {
            Ok((false, _)) => {}
            found => departures.push(format!(
                "witness {call:?}: refused behind the loss: {found:?}"
            )),
        }
        if matches!(call, Staging::UnitWrite | Staging::UnitRead) {
            if readings == 0 {
                departures.push(format!(
                    "control {call:?}: the unit call takes a serving-clock reading"
                ));
                continue;
            }
            match staging(call, Loss::AtReading(readings)) {
                Ok((false, at)) if at == readings => {}
                found => departures.push(format!(
                    "witness {call:?}: refused behind a loss latched at its own last clock reading \
                     {readings}: {found:?}"
                )),
            }
        }
    }
    for completion in COMPLETIONS {
        match lane(Fault::Gone, completion) {
            Ok(false) => {}
            found => departures.push(format!(
                "witness lane, {completion:?}: the Publish refuses Lost: {found:?}"
            )),
        }
    }
    for (fault, completion) in [Fault::Running, Fault::Wordless]
        .into_iter()
        .flat_map(|fault| COMPLETIONS.map(|completion| (fault, completion)))
    {
        match lane(fault, completion) {
            Ok(true) => {}
            found => departures.push(format!(
                "control lane, {fault:?}, {completion:?}: the Publish commits: {found:?}"
            )),
        }
    }
    assert!(departures.is_empty(), "{departures:#?}");
}

/// The simulated device's reset stop latches the queued Publish's `LossWord`, so the Publish returns `WriteRefused::Lost` and commits nothing.
#[test]
fn a_publish_queued_before_a_proven_reset_stop_of_the_simulated_device_refuses_lost() {
    assert_eq!(lane(Fault::ResetStop, Completion::Polled), Ok(false));
}
