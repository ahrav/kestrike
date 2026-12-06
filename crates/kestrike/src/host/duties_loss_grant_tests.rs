//! Capture staging and a queued Publish proceed when the device is available; latched device loss blocks both.

use super::capture::Pass;
use super::capture_tests::{CaptureDuties, capture_duties_under, policy_every};
use crate::host::lane::{Done, Job};
use crate::host::serve::loop_tests::{Stage, staged_over};
use crate::host::serve::tests::warm_volume_certified;
use crate::host::{Exit, Rerun};
use crate::storage::checkpoint::{
    Checkpoint, Cut, PossiblyNamed, StagedCheckpoint, UNIT_LEN, WriteRefused,
};
use crate::storage::store::Key;
use crate::storage::store_tests::shard;
use crate::storage::warm_sim::layout;
use crate::storage::{Encode, EngineBudget, Leftovers, UnitRefused};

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

fn staging(call: Staging, lost: bool) -> Granted {
    crate::storage::warm_sim::inline(|| {
        staged_over(warm_volume_certified(0), |mut stage| {
            let control = stage.rounds.control.clone();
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
            if lost {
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
                Staging::Discard => Ok(owner.discard(Leftovers {
                    saved: Vec::new(),
                    units: vec![Box::new([0; UNIT_LEN])],
                })),
            };
            staged.abandon(&mut possible);
            granted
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

fn lane(lost: bool, adopts: bool) -> Granted {
    staged_over(warm_volume_certified(0), |mut stage: Stage<'_>| {
        let mut duties = capture_duties_under(&stage, policy_every(1_000_000));
        duties.lane.inline_mut().defer();
        let store = stage.store.clone();
        let control = stage.rounds.control.clone();
        let requests = || store.0.borrow().requests(&Key::Shard(shard()));
        let mut granted = Err("premise: the pass queues its Publish".to_owned());
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                let capture = duties.capture.as_ref()?;
                if !matches!(capture.pass, Pass::Publishing { .. }) {
                    while duties.lane.inline_mut().release_deferred() {}
                    return exit;
                }
                let abandoned = capture.abandoned;
                let Some(queued) = publish_snapshot(&mut duties) else {
                    granted = Err("premise: the Publish waits deferred on the lane".into());
                    return Some(Exit::Stopped);
                };
                let before = requests();
                if lost {
                    control.set_gone();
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
                        (None, 0, true, None) if requests() > before => Ok(true),
                        (Some(WriteRefused::Lost), 1, true, None | Some(Exit::Rerun(Rerun::ControllerEvent)))
                            if requests() == before =>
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
                        match (published, issued, kept) {
                            (Ok(_), 1.., _) => Ok(true),
                            (Err(WriteRefused::Lost), 0, true) => Ok(false),
                            found => Err(format!(
                                "the Publish commits, or refuses Lost with no request and its set and stage as \
                                 queued: (result, requests, kept) = {found:?}"
                            )),
                        }
                    }
                    other => Err(format!("the release lands the Publish: {other:?}")),
                };
                Some(Exit::Stopped)
            },
        );
        let ended = match lost {
            true => Exit::Rerun(Rerun::ControllerEvent),
            false => Exit::Stopped,
        };
        if served.exit != ended {
            return Err(format!(
                "the tenure ends {ended:?}, the latched loss by its controller-event rerun: {:?}",
                served.exit
            ));
        }
        granted
    })
}

#[test]
fn staging_and_a_queued_publish_refuse_behind_a_latched_device_loss_and_proceed_with_none() {
    let mut departures = Vec::new();
    for call in STAGINGS {
        match staging(call, true) {
            Ok(false) => {}
            found => departures.push(format!(
                "witness {call:?}: refused behind the loss: {found:?}"
            )),
        }
    }
    for adopts in [false, true] {
        match lane(true, adopts) {
            Ok(false) => {}
            found => departures.push(format!(
                "witness lane, adopted {adopts}: the Publish refuses Lost: {found:?}"
            )),
        }
    }
    for call in STAGINGS {
        match staging(call, false) {
            Ok(true) => {}
            found => departures.push(format!(
                "control {call:?}: admitted with no loss: {found:?}"
            )),
        }
    }
    for adopts in [false, true] {
        match lane(false, adopts) {
            Ok(true) => {}
            found => departures.push(format!(
                "control lane, adopted {adopts}: the Publish commits: {found:?}"
            )),
        }
    }
    assert!(departures.is_empty(), "{departures:#?}");
}
