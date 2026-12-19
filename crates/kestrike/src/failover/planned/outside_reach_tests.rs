use super::*;
use crate::failover::records::{CodecError, Reach};

const SINGLE: [Reach; 2] = [Reach::Instance, Reach::Attached];

fn single(record: ShardRecord, reach: Reach) -> ShardRecord {
    ShardRecord {
        spare: None,
        standby: None,
        reach,
        ..record
    }
}

fn over_single(input: Input, reach: Reach) -> Input {
    match input {
        Input::Record(record) => Input::Record(single(record, reach)),
        Input::Published(Published::Acknowledged(record)) => {
            Input::Published(Published::Acknowledged(single(record, reach)))
        }
        Input::Certified(Certified::Acknowledged { record, floor }) => {
            Input::Certified(Certified::Acknowledged {
                record: single(record, reach),
                floor,
            })
        }
        other => other,
    }
}

fn same_host() -> [ExitKind; 3] {
    [
        ExitKind::Restart,
        ExitKind::Roll { publish: true },
        ExitKind::Roll { publish: false },
    ]
}

#[test]
fn outside_probe_a_single_reach_record_decodes_only_with_its_standby_unset() {
    for reach in SINGLE {
        let stored = single(receipt(0), reach);
        assert_eq!(ShardRecord::decode(&stored.encode()), Ok(stored));
        let named = ShardRecord {
            standby: Some(target()),
            ..stored
        };
        assert_eq!(
            ShardRecord::decode(&named.encode()),
            Err(CodecError::Field),
            "{reach:?}"
        );
    }
}

#[test]
fn outside_probe_a_roll_and_a_restart_over_a_single_reach_record_resume_standby() {
    for (kind, reach) in same_host()
        .into_iter()
        .flat_map(|kind| SINGLE.map(|reach| (kind, reach)))
    {
        let first = machine(kind).step(Input::Record(single(receipt(0), reach)));
        assert_eq!(first, Step::Resume(Resume::Standby), "{kind:?} {reach:?}");
        let script: Vec<Input> = (progress(kind).into_iter())
            .map(|input| over_single(input, reach))
            .collect();
        let steps = run(&mut machine(kind), &script);
        assert!(
            !steps.iter().any(|step| matches!(step, Step::Withdraw(_))),
            "{kind:?} {reach:?}: {steps:?}"
        );
    }
}

#[test]
fn outside_probe_a_standby_asked_of_shared_reach_alone_gives_single_reach_the_shared_steps() {
    for (kind, reach) in same_host()
        .into_iter()
        .flat_map(|kind| SINGLE.map(|reach| (kind, reach)))
    {
        let script = progress(kind);
        let shared = run(&mut machine(kind), &script);
        assert!(
            matches!(shared.last(), Some(Step::Withdraw(_))),
            "{kind:?}: {shared:?}"
        );
        let single_script: Vec<Input> = (script.iter().copied())
            .map(|input| over_single(input, reach))
            .collect();
        let (as_single, unnamed_shared) = with_plant(Plant::StandbyOfSharedReach, || {
            let unnamed = ShardRecord {
                standby: None,
                ..receipt(0)
            };
            (
                run(&mut machine(kind), &single_script),
                machine(kind).step(Input::Record(unnamed)),
            )
        });
        assert_eq!(as_single, shared, "{kind:?} {reach:?}");
        assert_eq!(unnamed_shared, Step::Resume(Resume::Standby), "{kind:?}");
    }
    for reach in SINGLE {
        let transferred = with_plant(Plant::StandbyOfSharedReach, || {
            machine(transfer()).step(Input::Record(single(receipt(0), reach)))
        });
        assert_eq!(transferred, Step::Resume(Resume::Standby), "{reach:?}");
    }
}
