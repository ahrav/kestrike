//! Planned ends reset the streak, so the next fault starts with a one-second backoff.

use super::table_tests::{Plant, Run, S, end, planned_end, tick};
use super::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
};
use crate::failover::records::VolumeId;
use crate::failover::report::{Ended, Phase};
use crate::host::link::{Incarnation, Status};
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
const ROLL_US: u64 = 50 * S;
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
fn eight_planned_ends_of_children_that_ran_75_seconds_each_start_the_next_child_one_second_behind_the_end_s_reading()
 {
    let waited = seconds_waited_and_streak_behind_each_end(&[Ends::Planned; 8], 75 * S);
    assert_eq!(waited, [(1, 0); 8]);
    let apart = microseconds_between_starts(Ends::Planned, 75 * S);
    assert_eq!(apart, [76 * S; 6]);
}

/// A planned end waits the first backoff whatever the length of its run: on either side of the 50 s of a
/// roll's least period and of the 60 s of the restart grace, behind an end that reads earlier than its start,
/// and behind a hand-over, whose close answers with the wake the end set.
#[test]
fn a_planned_end_waits_the_first_backoff_at_every_length_of_a_run() {
    let lengths = [
        0,
        1,
        S,
        START_US,
        ROLL_US - 1,
        ROLL_US,
        ROLL_US + 1,
        GRACE_US,
        GRACE_US + 1,
        HOUR_US,
    ];
    for ran_us in lengths {
        let apart = microseconds_between_starts(Ends::Planned, ran_us);
        assert_eq!(apart, [ran_us + S; 6], "runs of {ran_us} us");
        let waited = seconds_waited_and_streak_behind_each_end(&[Ends::Planned; 6], ran_us);
        assert_eq!(waited, [(1, 0); 6], "runs of {ran_us} us");
    }
    for ends in [Ends::Fault, Ends::RerunOfAnotherKind, Ends::RoleChanged] {
        let apart = microseconds_between_starts(ends, ROLL_US);
        assert_eq!(apart[0], ROLL_US + S, "{ends:?}");
    }

    let mut run = Run::under(policy(), None, None);
    let child = started(&mut run, 3 * S);
    let wake = Ok(Some(Output::Wake { at_us: 54 * S }));
    assert_eq!(run.step(planned_end(child, 53 * S)), wake);
    assert_eq!(run.step(tick(53 * S)), wake, "the end's own reading");
    assert_eq!(run.step(tick(54 * S - 1)), wake);
    assert_eq!(started(&mut run, 54 * S), 54 * S);
    let backdated = planned_end(54 * S, 53 * S);
    let wake = Ok(Some(Output::Wake { at_us: 55 * S }));
    assert_eq!(run.step(backdated), wake);
    let child = started(&mut run, 55 * S);
    let unpublished = Some(Incarnation::new(child).unwrap());
    let handed = Event::End {
        incarnation: Incarnation::new(child).unwrap(),
        now_us: 105 * S,
        label: Some(Ended::Rerun),
        planned: true,
        unpublished,
    };
    let publish = Output::Publish {
        incarnation: Incarnation::new(child).unwrap(),
    };
    assert_eq!(run.step(handed), Ok(Some(publish)));
    let taken = Event::Published {
        incarnation: Incarnation::new(child).unwrap(),
        accepted: true,
    };
    let wake = Ok(Some(Output::Wake { at_us: 106 * S }));
    assert_eq!(run.step(taken), wake);
    assert_eq!(run.step(tick(105 * S)), wake, "the end's own reading");
    assert_eq!(started(&mut run, 106 * S), 106 * S);
}

#[test]
fn control_a_core_that_backs_off_zero_behind_every_planned_end_fails_the_backoff_rule() {
    let script = |plant, ran_us| {
        let mut run = Run::under(policy(), plant, None);
        let child = started(&mut run, 3 * S);
        run.step(planned_end(child, 3 * S + ran_us))
    };
    let at_once = Some(Plant::EveryPlannedAtOnce);
    let lengths = [
        0,
        S,
        ROLL_US - 1,
        ROLL_US,
        ROLL_US + 1,
        GRACE_US + 1,
        HOUR_US,
    ];
    for ran_us in lengths {
        assert_eq!(
            script(at_once, ran_us),
            Err("a backoff above zero precedes each start"),
            "{ran_us}"
        );
        let wake = Ok(Some(Output::Wake {
            at_us: 4 * S + ran_us,
        }));
        assert_eq!(script(None, ran_us), wake, "{ran_us}");
    }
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

#[test]
fn a_start_reads_spaced_with_no_start_before_it_and_fifty_seconds_behind_the_start_before_it() {
    let mut core = Core::new(policy(), None, &Source::INITIAL).unwrap();
    let start = |core: &mut Core, now_us| match core.step(tick(now_us)) {
        Some(Output::Start { incarnation, .. }) => incarnation.get(),
        other => panic!("the tick at {now_us} starts an incarnation: {other:?}"),
    };
    assert!(core.spaced(3 * S), "no start stands before the first");
    let first = start(&mut core, 3 * S);
    assert_eq!(
        first,
        3 * S,
        "premise: the incarnation is its tick's reading"
    );
    // A planned end of a run of 10 s, the first backoff of 1 s, and the start behind it.
    let end = |core: &mut Core, child, now_us| core.step(planned_end(child, now_us));
    assert_eq!(
        end(&mut core, first, 13 * S),
        Some(Output::Wake { at_us: 14 * S })
    );
    assert!(!core.spaced(14 * S), "11 s behind the start before");
    assert!(!core.spaced(53 * S - 1), "one microsecond inside the 50 s");
    assert!(core.spaced(53 * S), "50 s behind the start before");
    let second = start(&mut core, 14 * S);
    // The second run lasts 50 s: its planned end waits the first backoff as every other, and the start behind
    // it reads spaced at the end's reading already.
    assert_eq!(
        end(&mut core, second, 64 * S),
        Some(Output::Wake { at_us: 65 * S })
    );
    assert!(core.spaced(64 * S), "50 s behind the second start");
    // A core built with the last incarnation its caller knows reads that start as the one before.
    let last = Incarnation::new(100 * S);
    let mut rebuilt = Core::new(policy(), last, &Source::INITIAL).unwrap();
    assert!(!rebuilt.spaced(150 * S - 1) && rebuilt.spaced(150 * S));
    // A tick that reads below the last incarnation is numbered one above it, so the start behind it reads
    // the time between the two short by that much, and never long.
    assert_eq!(start(&mut rebuilt, 90 * S), 100 * S + 1);
    assert!(!rebuilt.spaced(150 * S) && rebuilt.spaced(150 * S + 1));
}
