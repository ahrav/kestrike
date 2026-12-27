//! Planned ends reset the streak, so the next fault starts with a one-second backoff.

use super::table_tests::{Plant, Run, S, end, planned_end, tick};
use super::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::link::Status;
use crate::host::supervise_rules as rules;
use crate::host::time_namespace::Source;
use crate::net::ownership::Shard;

fn policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: 42 * S,
        start_us: 10 * S,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

#[derive(Debug, Clone, Copy)]
enum Ends {
    Planned,
    RerunOfAnotherKind,
    Fault,
    RoleChanged,
}

const START_US: u64 = 10 * S;
const GRACE_US: u64 = 60 * S;
const HOUR_US: u64 = 3_600 * S;

fn started(run: &mut Run, now_us: u64) -> u64 {
    match run.step(tick(now_us)) {
        Ok(Some(Output::Start { incarnation, .. })) => incarnation.get(),
        other => panic!("the tick at {now_us} starts an incarnation: {other:?}"),
    }
}

fn seconds_waited_and_streak_behind_each_end(script: &[Ends], ran_us: u64) -> Vec<(u64, u32)> {
    let script: Vec<(Ends, u64)> = script.iter().map(|ends| (*ends, ran_us)).collect();
    waited_behind(&script)
}

fn waited_behind(script: &[(Ends, u64)]) -> Vec<(u64, u32)> {
    stepped(script).0
}

fn microseconds_between_starts(ends: Ends, ran_us: u64) -> Vec<u64> {
    let starts = stepped(&[(ends, ran_us); 6]).1;
    starts.windows(2).map(|pair| pair[1] - pair[0]).collect()
}

fn stepped(script: &[(Ends, u64)]) -> (Vec<(u64, u32)>, Vec<u64>) {
    let mut run = Run::under(policy(), None, None);
    let mut now_us = S;
    let mut child = started(&mut run, now_us);
    let mut waited = Vec::new();
    let mut starts = vec![now_us];
    for (ends, ran_us) in script {
        now_us += ran_us;
        let event = match ends {
            Ends::Planned => planned_end(child, now_us),
            Ends::RerunOfAnotherKind => end(child, now_us, Some(Ended::Rerun), None),
            Ends::Fault => end(child, now_us, Some(Ended::Fault), None),
            Ends::RoleChanged => end(child, now_us, Some(Ended::RoleChanged), None),
        };
        let Ok(Some(Output::Wake { at_us })) = run.step(event) else {
            panic!("the end of the running child starts a backoff");
        };
        waited.push(((at_us - now_us) / S, run.subject.core.streak()));
        now_us = at_us;
        child = started(&mut run, now_us);
        starts.push(now_us);
    }
    (waited, starts)
}

#[test]
fn eight_planned_ends_of_children_that_ran_75_seconds_each_wait_one_second() {
    let waited = seconds_waited_and_streak_behind_each_end(&[Ends::Planned; 8], 75 * S);
    assert_eq!(waited, [(1, 0); 8]);
}

#[test]
fn a_fault_between_two_planned_ends_starts_the_streak_at_one() {
    use Ends::{Fault, Planned};
    let waited = seconds_waited_and_streak_behind_each_end;
    assert_eq!(
        waited(&[Planned, Fault, Planned], 5 * S),
        [(1, 0), (1, 1), (1, 0)]
    );
    assert_eq!(
        waited(&[Planned, Fault, Fault, Fault, Planned], 5 * S),
        [(1, 0), (1, 1), (2, 2), (4, 3), (1, 0)]
    );
}

#[test]
fn a_planned_end_behind_three_faults_waits_one_second() {
    use Ends::{Fault, Planned};
    let script = [Fault, Fault, Fault, Planned, Fault, Fault];
    let waited = seconds_waited_and_streak_behind_each_end(&script, 5 * S);
    assert_eq!(waited, [(1, 1), (2, 2), (4, 3), (1, 0), (1, 1), (2, 2)]);
}

#[test]
fn a_rerun_of_another_kind_than_the_planned_end_counts_in_the_streak() {
    let script = [Ends::RerunOfAnotherKind; 5];
    let waited = seconds_waited_and_streak_behind_each_end(&script, 5 * S);
    assert_eq!(waited, [(1, 1), (2, 2), (4, 3), (8, 4), (8, 5)]);
}

#[test]
fn the_end_that_changes_the_role_behind_three_ends_of_an_hour_s_wait_each_waits_one_second() {
    use Ends::{RerunOfAnotherKind, RoleChanged};
    let row = [
        (RerunOfAnotherKind, HOUR_US),
        (RerunOfAnotherKind, HOUR_US),
        (RerunOfAnotherKind, HOUR_US),
        (RoleChanged, HOUR_US),
    ];
    assert_eq!(waited_behind(&row), [(1, 0); 4]);
    for earlier in 0..=5 {
        let mut script = vec![(RerunOfAnotherKind, HOUR_US); earlier];
        script.push((RoleChanged, HOUR_US));
        assert_eq!(waited_behind(&script), vec![(1, 0); earlier + 1]);
    }
}

#[test]
fn a_child_that_ends_inside_the_start_bound_again_and_again_climbs_to_the_cap() {
    let climbs = [(1, 1), (2, 2), (4, 3), (8, 4), (8, 5), (8, 6)];
    for ends in [Ends::Fault, Ends::RerunOfAnotherKind] {
        for ran_us in [0, 1, S, START_US] {
            let waited = seconds_waited_and_streak_behind_each_end(&[ends; 6], ran_us);
            assert_eq!(waited, climbs, "{ends:?} behind runs of {ran_us} us");
        }
    }
}

#[test]
fn a_child_that_ends_past_the_start_bound_inside_the_restart_grace_climbs_to_the_cap() {
    let climbs = [(1, 1), (2, 2), (4, 3), (8, 4), (8, 5), (8, 6)];
    for ends in [Ends::Fault, Ends::RerunOfAnotherKind] {
        for ran_us in [START_US + 1, 11 * S, 59 * S, GRACE_US] {
            let waited = seconds_waited_and_streak_behind_each_end(&[ends; 6], ran_us);
            assert_eq!(waited, climbs, "{ends:?} behind runs of {ran_us} us");
        }
        let apart = microseconds_between_starts(ends, 11 * S);
        assert_eq!(apart, [12 * S, 13 * S, 15 * S, 19 * S, 19 * S, 19 * S]);
    }
}

#[test]
fn a_run_one_microsecond_past_the_restart_grace_held_and_its_end_waits_one_second() {
    for ends in [Ends::Fault, Ends::RerunOfAnotherKind] {
        for ran_us in [GRACE_US + 1, 75 * S, HOUR_US] {
            let waited = seconds_waited_and_streak_behind_each_end(&[ends; 6], ran_us);
            assert_eq!(waited, [(1, 0); 6], "{ends:?} behind runs of {ran_us} us");
        }
        let apart = microseconds_between_starts(ends, GRACE_US + 1);
        assert_eq!(apart, [61 * S + 1; 6]);
    }
    let mixed = [
        (Ends::Fault, 0),
        (Ends::Fault, GRACE_US),
        (Ends::Fault, 0),
        (Ends::Fault, GRACE_US + 1),
        (Ends::Fault, 0),
        (Ends::Fault, 0),
    ];
    let waited = waited_behind(&mixed);
    assert_eq!(waited, [(1, 1), (2, 2), (4, 3), (1, 0), (1, 1), (2, 2)]);
}

#[test]
fn an_end_that_changes_the_role_leaves_the_streak_as_it_stood() {
    use Ends::{Fault, RoleChanged};
    let waited = seconds_waited_and_streak_behind_each_end;
    assert_eq!(waited(&[RoleChanged, Fault], 0), [(1, 0), (1, 1)]);
    assert_eq!(
        waited(&[Fault, Fault, Fault, RoleChanged, Fault, Fault], 0),
        [(1, 1), (2, 2), (4, 3), (4, 3), (8, 4), (8, 5)]
    );
}

#[test]
fn a_process_that_loops_between_two_roles_climbs_to_the_cap() {
    use Ends::{Fault, RoleChanged};
    let waited = seconds_waited_and_streak_behind_each_end;
    for ran_us in [0, START_US, GRACE_US] {
        assert_eq!(
            waited(&[RoleChanged; 7], ran_us),
            [(1, 0), (1, 1), (2, 2), (4, 3), (8, 4), (8, 5), (8, 6)]
        );
    }
    let by_turns = [
        RoleChanged,
        Fault,
        RoleChanged,
        Fault,
        RoleChanged,
        Fault,
        RoleChanged,
        Fault,
        RoleChanged,
    ];
    assert_eq!(
        waited(&by_turns, 0),
        [
            (1, 0),
            (1, 1),
            (1, 1),
            (2, 2),
            (2, 2),
            (4, 3),
            (4, 3),
            (8, 4),
            (8, 4)
        ]
    );
}

#[test]
fn a_hundred_tenures_that_end_as_planned_at_once_start_one_second_apart() {
    let mut run = Run::under(policy(), None, None);
    let mut starts = Vec::new();
    let mut now_us = S;
    while starts.len() <= 100 {
        if let Ok(Some(Output::Start { incarnation, .. })) = run.step(tick(now_us)) {
            starts.push(now_us);
            let ended = run.step(planned_end(incarnation.get(), now_us));
            assert_eq!(ended, Ok(Some(Output::Wake { at_us: now_us + S })));
        }
        now_us += S / 4;
    }
    let each_second: Vec<u64> = (1..=101).map(|second| second * S).collect();
    assert_eq!(starts, each_second);

    let mut at_once = Run::under(policy(), Some(Plant::NoBackoff), None);
    let child = started(&mut at_once, S);
    assert_eq!(at_once.step(planned_end(child, S)), Err(rules::BACKOFF));
}

#[test]
fn the_keeper_s_planned_end_resets_the_streak_and_hands_the_status_over() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let mut keeper = Unpublished::new();
    let mut now_us = S;
    let start = |core: &mut Core, now_us| match core.step(tick(now_us)) {
        Some(Output::Start { incarnation, .. }) => incarnation,
        other => panic!("the tick at {now_us} starts an incarnation: {other:?}"),
    };
    for wait in [1, 2, 4] {
        let child = start(&mut core, now_us);
        let wake = Some(Output::Wake {
            at_us: now_us + wait * S,
        });
        let fault = Some(Ended::Fault);
        assert_eq!(keeper.end(&mut core, child, now_us, fault, None), wake);
        now_us += wait * S;
    }
    let incarnation = start(&mut core, now_us);
    let volume = VolumeId::new("vol-1").unwrap();
    let run = (41, incarnation);
    let status = Box::new(Status::idle(
        Shard::new(1).unwrap(),
        volume,
        run,
        Phase::Withdrawn,
    ));
    let rerun = Some(Ended::Rerun);
    assert_eq!(
        keeper.planned_end(&mut core, incarnation, now_us, rerun, Some(status.clone())),
        Some(Output::Publish { incarnation })
    );
    assert_eq!(keeper.status(incarnation), Some(&*status));
    assert_eq!((core.streak(), core.ended()), (0, rerun));
    let taken = Event::Published {
        incarnation,
        accepted: true,
    };
    let wake = Some(Output::Wake { at_us: now_us + S });
    assert_eq!(core.step(taken), wake);
}
