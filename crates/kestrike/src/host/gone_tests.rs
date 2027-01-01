use super::{Gone, Named};
use crate::failover::detect::tests::clock;
use crate::failover::records::VolumeId;
use crate::failover::report::alarm_tests::controls;
use crate::failover::report::{Ended, Phase, Reader, RecordedRole, Recovery, VolumeEntry};
use crate::failover::serving::State;
use crate::failover::sim::host;
use crate::host::agent::Inputs as Turn;
use crate::host::agent::tests::{reader_key, serves_under_a_park_or_a_hold};
use crate::host::duties::STATUS_US;
use crate::host::incarnation::tests::agent_on;
use crate::host::incarnation::tests::parked_entry::statuses_of_a_retired_tenure;
use crate::host::link::{ENDINGS, Incarnation, Status};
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

/// The entry of `status` in the report that the agent of the owner's host seals behind one turn over it, as a
/// report's reader decodes it.
fn sealed(status: Status) -> VolumeEntry {
    let own = crate::host::recover_tests::inputs().holder().host;
    let (mut agent, _) = agent_on(own, host(23));
    let inputs = Turn {
        statuses: &[status],
        clock: clock(STATUS_US),
        ..Turn::NONE
    };
    let out = agent.turn(STATUS_US, inputs);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    let report = out.report.expect("the turn's report");
    let report = Reader::default().accept(&report, reader_key).unwrap();
    assert_eq!(report.entries.len(), 1, "the owner's one entry");
    report.entries[0]
}

/// The status of an owner that is gone is built over the last status that owner published, as the supervisor's
/// relay holds it. The last statuses are a real owner's here: the last one it published while it served, whose
/// entry reads `Serving`, and the one of the turn that ended its tenure, whose entry reads `Withdrawn`. Under
/// every exit label, and for a run that is the publisher's or a later one, the final status has the phase
/// `Parked` and its entry, as the host's agent seals it, reads no serving state over the serving status and
/// `Withdrawn` over the withdrawn one: none reads `Serving`.
#[test]
fn the_final_status_over_an_owner_s_own_last_status_reads_no_service_under_its_park() {
    let statuses = statuses_of_a_retired_tenure();
    let last = |phase: Phase, state: State| {
        let reads = |status: &&Status| {
            let entry = status.entry.filter(|_| status.phase == phase);
            entry.is_some_and(|entry| entry.serving == Some(state))
        };
        *(statuses.iter().rev().find(reads)).expect("the owner published such a status")
    };
    let lasts = [
        (last(Phase::Serving, State::Serving), None),
        (
            last(Phase::Withdrawn, State::Withdrawn),
            Some(State::Withdrawn),
        ),
    ];
    for (last, kept) in lasts {
        let named = Named {
            shard: last.shard,
            volume: last.volume,
            process: last.incarnation,
        };
        let later = Incarnation::new(last.incarnation.get() + 1);
        let runs = |label| [(label, None), (label, later)];
        for (label, run) in ENDINGS.into_iter().flat_map(runs) {
            let row = (last.phase, label, run);
            let gone = Gone {
                label: Some(label),
                incarnation: run,
            };
            let status = gone.status(Some(&last), named).expect("a final status");
            assert_eq!(status.phase, Phase::Parked, "{row:?}");
            let entry = status.entry.expect("the final status keeps an entry");
            assert_eq!(entry.phase, Some(Phase::Parked), "{row:?}");
            assert_ne!(entry.serving, Some(State::Serving), "{row:?}");
            let entry = sealed(status);
            assert_eq!(
                (entry.phase, entry.ended, entry.serving),
                (Some(Phase::Parked), Some(label), kept),
                "{row:?}: the sealed entry"
            );
            assert!(!serves_under_a_park_or_a_hold(&entry), "{row:?}");
        }
    }
}
