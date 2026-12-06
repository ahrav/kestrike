//! Capture staging and a queued Publish proceed when the device is available; latched device loss blocks both.

use super::capture::Pass;
use super::capture_tests::{CaptureDuties, capture_duties_under, policy_every};
use crate::host::lane::{Done, Job};
use crate::host::serve::loop_tests::{Stage, read_held, staged_over};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, Rerun};
use crate::storage::checkpoint::{
    Checkpoint, Cut, PossiblyNamed, StagedCheckpoint, UNIT_LEN, WriteRefused,
};
use crate::storage::device::sim::QuiesceMode;
use crate::storage::gate_fixture::{Latching, OwnerClock, Strategy};
use crate::storage::store::Key;
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::layout;
use crate::storage::{
    Encode, EngineBudget, Leftovers, PARK_RECOVERY, QuiesceProgress, Quiesced, UnitRefused,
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
            cut.save(Vec::new());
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

fn publish_snapshot(duties: &mut CaptureDuties<'_>) -> Option<(String, String)> {
    duties
        .lane
        .inline_mut()
        .deferred()
        .find_map(|job| match job {
            Job::Publish(publish) => Some((
                format!("{:?}", publish.possible),
                format!("{:?}", publish.staged),
            )),
            _ => None,
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Fault {
    Running,
    Gone,
    ResetStop,
}

fn lane(fault: Fault, adopts: bool) -> Granted {
    crate::storage::warm_sim::inline(|| lane_inline(fault, adopts))
}

fn lane_inline(fault: Fault, adopts: bool) -> Granted {
    staged_over(warm_volume_certified(0), |mut stage: Stage<'_>| {
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000));
        duties.lane.inline_mut().defer();
        let store = stage.store.clone();
        let control = stage.rounds.control.clone();
        let requests = || store.0.borrow().requests(&Key::Shard(shard()));
        let commits = || store.0.borrow().commit_count(&Key::Shard(shard()));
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
                let Some(queued) = publish_snapshot(&mut duties) else {
                    granted = Err("premise: the Publish waits deferred on the lane".into());
                    return Some(Exit::Stopped);
                };
                if fault == Fault::ResetStop && control.pending() == 0 {
                    hold.set(true);
                    return exit;
                }
                let before = requests();
                let committed = commits();
                match fault {
                    Fault::Running => {}
                    Fault::Gone => control.set_gone(),
                    Fault::ResetStop => {
                        control.set_quiesce(QuiesceMode::Reset);
                        let stopped = owner.close(now);
                        if stopped != QuiesceProgress::Quiesced(Quiesced::DeviceStopped) {
                            granted = Err(format!(
                                "premise: the close proves the device's reset stop: {stopped:?}"
                            ));
                            return Some(Exit::Stopped);
                        }
                        if !owner.loss_word().is_some_and(|word| word.is_lost()) {
                            granted = Err(
                                "the stopped owner's table forwards the simulated device's handle, which reads \
                                 the flag its reset stored"
                                    .into(),
                            );
                            return Some(Exit::Stopped);
                        }
                    }
                }
                duties.lane.inline_mut().release_deferred();
                if adopts {
                    let adopted = duties.turn(owner, now);
                    let capture = duties.capture.as_ref()?;
                    granted = match (
                        capture.refusal,
                        capture.abandoned - abandoned,
                        duties.unsettled.is_none(),
                        adopted,
                    ) {
                        (None, 0, true, None) if requests() > before && commits() == committed + 1 => {
                            Ok(true)
                        }
                        (Some(WriteRefused::Lost), 1, true, None)
                            if requests() == before && commits() == committed =>
                        {
                            Ok(false)
                        }
                        found => Err(format!(
                            "the owner's turn adopts the Publish as committed, or as refused Lost with no request, \
                             no unsettled write and no withdrawal: (refusal, abandoned, settled, exit) = {found:?}"
                        )),
                    };
                    return Some(Exit::Stopped);
                }
                let issued = requests() - before;
                granted = match duties.lane.poll() {
                    Some(Done::Publish {
                        possible,
                        staged,
                        published,
                    }) => {
                        let kept = (format!("{possible:?}"), format!("{staged:?}")) == queued;
                        let commit = commits() - committed;
                        match (published, issued, kept, commit) {
                            (Ok(_), 1.., _, 1) => Ok(true),
                            (Err(WriteRefused::Lost), 0, true, 0) => Ok(false),
                            found => Err(format!(
                                "the Publish commits, or refuses Lost with no request and its set and stage as \
                                 queued: (result, requests, kept, commits) = {found:?}"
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
            Fault::Running | Fault::ResetStop => Exit::Stopped,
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
    for adopts in [false, true] {
        match lane(Fault::Gone, adopts) {
            Ok(false) => {}
            found => departures.push(format!(
                "witness lane, adopted {adopts}: the Publish refuses Lost: {found:?}"
            )),
        }
    }
    for adopts in [false, true] {
        match lane(Fault::Running, adopts) {
            Ok(true) => {}
            found => departures.push(format!(
                "control lane, adopted {adopts}: the Publish commits: {found:?}"
            )),
        }
    }
    assert!(departures.is_empty(), "{departures:#?}");
}

#[test]
fn a_publish_queued_before_a_proven_reset_stop_of_the_simulated_device_refuses_lost() {
    assert_eq!(lane(Fault::ResetStop, false), Ok(false));
}
