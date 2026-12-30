use super::{Gone, Named};
use crate::failover::records::VolumeId;
use crate::failover::report::alarm_tests::controls;
use crate::failover::report::{Ended, Phase, RecordedRole, Recovery, VolumeEntry};
use crate::failover::serving::State;
use crate::host::link::{Incarnation, Status};
use crate::net::ownership::Shard;

const NAME: &str = "vol-0123456789abcd21";

fn incarnation(value: u64) -> Incarnation {
    Incarnation::new(value).unwrap()
}

fn named() -> Named {
    Named {
        shard: Shard::new(2).unwrap(),
        volume: VolumeId::new(NAME).unwrap(),
        process: incarnation(5),
    }
}

fn published(phase: Phase, serving: State) -> Status {
    let Named { shard, volume, .. } = named();
    let entry = VolumeEntry {
        volume,
        shard,
        serving: Some(serving),
        served: Some(70),
        withheld: true,
        recovery: Recovery {
            attempts: Some(2),
            ..controls::owner().recovery
        },
        ..controls::owner()
    };
    Status {
        tenure: entry.tenure,
        entry: Some(entry),
        ended: Some(Ended::Rerun),
        ..Status::idle(shard, volume, (1, incarnation(8)), phase)
    }
}

fn gone(label: Ended, last: Option<u64>) -> Gone {
    Gone {
        label: Some(label),
        incarnation: last.map(incarnation),
    }
}

#[test]
fn an_owner_that_published_nothing_is_reported_where_it_ended_by_a_fault_alone() {
    let stopped = gone(Ended::Stopped, None);
    assert_eq!(stopped.status(None, named()), None);
    let status = gone(Ended::Fault, None).status(None, named()).unwrap();
    assert_eq!(status.entry.unwrap().recovery.attempts, None);
    assert_eq!(
        (status.volume, status.shard, status.incarnation),
        (named().volume, named().shard, incarnation(5))
    );
    let entry = status.entry.unwrap();
    assert_eq!(
        (entry.role, entry.phase, entry.ended),
        (
            Some(RecordedRole::Owner),
            Some(Phase::Parked),
            Some(Ended::Fault)
        )
    );
    let started = gone(Ended::Fault, Some(9)).status(None, named()).unwrap();
    assert_eq!(started.incarnation, incarnation(9));
}

#[test]
fn the_last_status_of_a_serving_owner_is_not_offered_again_as_one_that_serves() {
    let last = published(Phase::Serving, State::Serving);
    for (label, start, run, attempts) in [(Ended::Fault, 9, 9, 0), (Ended::Stopped, 8, 8, 2)] {
        let status = gone(label, Some(start)).status(Some(&last), named());
        let status = status.unwrap();
        assert!(!status.served());
        assert_eq!(
            (status.phase, status.ended, status.tenure),
            (Phase::Parked, Some(label), None)
        );
        assert_eq!(status.incarnation, incarnation(run));
        let entry = status.entry.unwrap();
        assert_eq!((entry.serving, entry.withheld), (None, false));
        assert_eq!(
            (entry.phase, entry.ended),
            (Some(Phase::Parked), Some(label))
        );
        let was = last.entry.unwrap();
        assert_eq!((entry.tenure, entry.served), (was.tenure, was.served));
        assert_eq!(entry.recovery.attempts, Some(attempts));
        assert!(entry.encode().is_ok());
    }
    let last = published(Phase::Withdrawn, State::Withdrawn);
    let status = gone(Ended::Fault, None).status(Some(&last), named());
    let entry = status.unwrap().entry.unwrap();
    assert_eq!(
        (entry.serving, entry.withheld),
        (Some(State::Withdrawn), true)
    );
}
