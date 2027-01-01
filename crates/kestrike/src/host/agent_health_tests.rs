use super::tests::{
    OWN, agent, agent_reporting_each, beat_to, directory, fired, nominate, nominated, nominations,
    placement, planted, reader_key, record, status,
};
use super::{Agent, HostSample, Inputs, Outputs, RESTART_GRACE_US, STALE_US, Synced};
use crate::failover::detect::host::WatchRefusal;
use crate::failover::detect::tests::clock;
use crate::failover::records::{ShardRecord, VolumeId};
use crate::failover::report::{
    Ended, Gauge, Health, HostState, Members, Metadata, Phase, Reader, RecordedRole, VolumeEntry,
    Withdrawal,
};
use crate::failover::serving::State;
use crate::host::link::{Incarnation, Status, StatusCell};
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
};
use crate::host::time_namespace::Source;
use crate::net::ownership::{ActivatedEpoch, Shard, ShardGeneration};

const S: u64 = 1_000_000;
const GRACE: u64 = 60 * S;
const _: () = assert!(RESTART_GRACE_US == GRACE && STALE_US == 3 * S);

fn turn(
    agent: &mut Agent,
    now: u64,
    records: Option<&[ShardRecord]>,
    statuses: &[Status],
) -> Outputs {
    let placement = placement();
    let listed = directory(1, &placement);
    let sync = records.map(|records| Synced {
        records,
        directory: &listed,
    });
    let inputs = Inputs {
        statuses,
        sync,
        clock: clock(now),
        ..Inputs::NONE
    };
    let out = agent.turn(now, inputs);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    out
}

fn named() -> [ShardRecord; 1] {
    [record(1, OWN, Some(11))]
}

fn start(number: u64, phase: Phase, ended: Option<Ended>) -> Status {
    let first = status(1, Phase::Starting).incarnation.get();
    Status {
        incarnation: Incarnation::new(first + number).unwrap(),
        ended,
        ..status(1, phase)
    }
}

fn after_starts(count: u64) -> Agent {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[status(1, Phase::Serving)]);
    for number in 1..=count {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, number * 10 * S, None, &[starting]);
    }
    agent
}

#[test]
fn a_later_start_begins_no_new_grace_once_one_grace_has_passed_since_the_first_unserved_start() {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[status(1, Phase::Serving)]);
    for number in 1..=10_u64 {
        let label = match number % 2 {
            0 => Ended::Refused,
            _ => Ended::Rerun,
        };
        let starting = start(number, Phase::Starting, Some(label));
        let at = number * 10 * S;
        turn(&mut agent, at, None, &[starting]);
        if number <= 7 {
            assert!(
                agent.healthy(at + GRACE),
                "behind start {number} under {label:?}: true up to one grace behind {at}"
            );
            assert!(
                !agent.healthy(at + GRACE + 1),
                "behind start {number} under {label:?}: false past one grace behind {at}"
            );
        } else {
            assert!(
                !agent.healthy(at),
                "start {number} under {label:?} comes {} s behind the first, at 10 s",
                (number - 1) * 10
            );
        }
    }
}

#[test]
fn a_second_start_past_the_grace_keeps_its_own_grace_and_a_third_turns_the_bit() {
    let mut agent = after_starts(1);
    let second = start(2, Phase::Starting, Some(Ended::Fault));
    turn(&mut agent, 100 * S, None, &[second]);
    assert!(agent.healthy(100 * S + GRACE), "one end short of a tenure");
    assert!(!agent.healthy(100 * S + GRACE + 1));
    let third = start(3, Phase::Starting, Some(Ended::Fault));
    turn(&mut agent, 110 * S, None, &[third]);
    assert!(
        !agent.healthy(110 * S),
        "two ends short of a tenure, 100 s behind the first start"
    );
}

#[test]
fn one_incarnation_that_keeps_publishing_is_never_judged_by_its_length() {
    let mut agent = after_starts(1);
    for step in 1..=20_u64 {
        let at = (10 + step * 30) * S;
        let progress = start(1, Phase::Recovering, Some(Ended::Rerun));
        turn(&mut agent, at, None, &[progress]);
        assert!(agent.healthy(at + GRACE), "progress at {at}");
        assert!(!agent.healthy(at + GRACE + 1), "progress at {at}");
    }
}

#[test]
fn a_load_that_progresses_and_ends_again_and_again_turns_the_bit_at_its_third_start() {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[]);
    for number in 1..=2_u64 {
        let began = (number - 1) * 128 * S;
        let starting = start(number, Phase::Starting, Some(Ended::Fault));
        turn(&mut agent, began, None, &[starting]);
        for step in 1..=4_u64 {
            let at = began + step * 30 * S;
            let progress = start(number, Phase::Recovering, Some(Ended::Fault));
            turn(&mut agent, at, None, &[progress]);
            assert!(agent.healthy(at + GRACE), "incarnation {number} at {at}");
        }
    }
    assert!(
        agent.healthy(256 * S - 1),
        "two loads of 120 s, the second started at 128 s"
    );
    let third = start(3, Phase::Starting, Some(Ended::Fault));
    turn(&mut agent, 256 * S, None, &[third]);
    assert!(!agent.healthy(256 * S), "the third start, at 256 s");
    let progress = start(3, Phase::Recovering, Some(Ended::Fault));
    turn(&mut agent, 286 * S, None, &[progress]);
    assert!(!agent.healthy(286 * S), "its progress renews nothing");
}

#[test]
fn a_second_starting_status_of_one_incarnation_neither_counts_nor_renews_the_clock() {
    let mut agent = after_starts(1);
    let again = start(1, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 50 * S, None, &[again]);
    assert!(agent.healthy(10 * S + GRACE), "the receipt at 10 s counts");
    assert!(
        !agent.healthy(10 * S + GRACE + 1),
        "the receipt at 50 s renewed the clock"
    );
    let second = start(2, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 71 * S, None, &[second]);
    assert!(
        agent.healthy(71 * S + GRACE),
        "start 2, at 71 s, is the second start: as the third it would turn the bit, 61 s behind the first"
    );
    let third = start(3, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 80 * S, None, &[third]);
    assert!(!agent.healthy(80 * S), "start 3, at 80 s, is the third");
}

#[test]
fn starts_that_each_follow_the_last_by_one_grace_read_healthy_for_two_graces() {
    let mut agent = agent();
    let first = start(1, Phase::Starting, None);
    turn(&mut agent, 0, Some(&named()), &[first]);
    assert!(agent.healthy(GRACE), "one grace behind start 1");
    let second = start(2, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, GRACE, None, &[second]);
    assert!(agent.healthy(2 * GRACE), "one grace behind start 2");
    let third = start(3, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 2 * GRACE, None, &[third]);
    assert!(
        !agent.healthy(2 * GRACE),
        "start 3, at 120 s, comes two graces behind the first"
    );
}

#[test]
fn behind_the_turn_only_a_serving_status_renews_the_clock_and_the_next_start_begins_a_new_one() {
    let mut agent = after_starts(9);
    let short_of_serving = [
        (92, Phase::Recovering),
        (94, Phase::Standby),
        (96, Phase::Withdrawn),
    ];
    for (at, phase) in short_of_serving {
        let status = start(9, phase, Some(Ended::Rerun));
        turn(&mut agent, at * S, None, &[status]);
        assert!(
            !agent.healthy(at * S),
            "{phase:?} of the ninth start, at {at} s, renewed the clock"
        );
    }
    let serving = start(9, Phase::Serving, Some(Ended::Rerun));
    turn(&mut agent, 100 * S, None, &[serving]);
    assert!(agent.healthy(100 * S + GRACE), "Serving at 100 s");
    assert!(!agent.healthy(100 * S + GRACE + 1), "Serving at 100 s");
    for number in 10..=16_u64 {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, (number + 1) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(170 * S + GRACE),
        "start 16, at 170 s, comes one grace behind start 10, the first behind the served tenure"
    );
    assert!(!agent.healthy(170 * S + GRACE + 1));
    let starting = start(17, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 180 * S, None, &[starting]);
    assert!(!agent.healthy(180 * S), "start 17, at 180 s");
}

/// A `Parked` or `Closing` row is exempt from the silence rule while its receipt is fresh. Its silence counts
/// from that receipt when the row renews the silence clock.
#[test]
fn a_parked_or_closing_row_is_exempt_from_silence_only_while_its_receipt_is_fresh() {
    for phase in [Phase::Parked, Phase::Closing] {
        let mut gone = agent();
        turn(&mut gone, 0, Some(&named()), &[status(1, phase)]);
        assert!(gone.healthy(STALE_US + 1), "{phase:?}: stale at 3 s");
        assert!(gone.healthy(GRACE), "{phase:?}: at the grace");
        assert!(
            !gone.healthy(GRACE + 1),
            "{phase:?}: the process published once, and the grace counts from that receipt"
        );

        let mut living = agent();
        turn(&mut living, 0, Some(&named()), &[status(1, phase)]);
        for second in 1..=200 {
            turn(&mut living, second * S, None, &[status(1, phase)]);
        }
        assert!(
            living.healthy(200 * S + GRACE),
            "{phase:?}: one grace behind the publication at 200 s"
        );
        assert!(!living.healthy(200 * S + GRACE + 1), "{phase:?}");

        let mut short = agent();
        short.set_restart_grace(S);
        turn(&mut short, 0, Some(&named()), &[status(1, phase)]);
        assert!(
            short.healthy(STALE_US),
            "{phase:?}: fresh at 3 s under a grace of 1 s"
        );
        assert!(
            !short.healthy(STALE_US + 1),
            "{phase:?}: stale past 3 s under a grace of 1 s"
        );
    }
    let mut serving = agent();
    serving.set_restart_grace(S);
    turn(
        &mut serving,
        0,
        Some(&named()),
        &[status(1, Phase::Serving)],
    );
    assert!(
        !serving.healthy(S + 1),
        "a fresh Serving row is silent past a grace of 1 s"
    );
}

#[test]
fn a_park_behind_a_turned_clock_is_exempt_while_it_publishes_and_silent_once_its_row_is_stale() {
    let mut agent = after_starts(9);
    for second in 91..=300 {
        let parked = start(9, Phase::Parked, Some(Ended::Refused));
        turn(&mut agent, second * S, None, &[parked]);
        assert!(
            agent.healthy(second * S + STALE_US),
            "parked and published at {second} s"
        );
    }
    assert!(
        !agent.healthy(300 * S + STALE_US + 1),
        "the silence counts from the first start's receipt at 10 s"
    );
}

#[test]
fn under_the_supervisor_s_backoff_the_bit_turns_at_the_first_start_more_than_one_grace_behind_the_first()
 {
    let policy = working_policy();
    for (run_us, turning, inside_us) in [(0, 11, 55 * S), (8 * S, 6, 47 * S)] {
        let (mut core, mut keeper) = (
            Core::new(policy, None, &Source::INITIAL).unwrap(),
            Unpublished::new(),
        );
        let mut agent = agent();
        turn(&mut agent, 0, Some(&named()), &[]);
        let (mut starts, mut now, mut turned) = (Vec::new(), S, None);
        for number in 1..=12_usize {
            let Some(Output::Start {
                incarnation,
                ended,
                unsettled: _,
            }) = core.step(Event::Tick { now_us: now })
            else {
                panic!("a tick at a backoff's end starts the next incarnation");
            };
            let starting = Status {
                incarnation,
                ended,
                ..status(1, Phase::Starting)
            };
            let before = agent.healthy(now);
            turn(&mut agent, now, None, &[starting]);
            if turned.is_none() && !agent.healthy(now) {
                assert!(before, "healthy up to start {number}");
                turned = Some(number);
            }
            starts.push(now);
            let rerun = Some(Ended::Rerun);
            let Some(Output::Wake { at_us }) =
                keeper.end(&mut core, incarnation, now + run_us, rerun, None)
            else {
                panic!("the end of the running incarnation starts a backoff");
            };
            now = at_us;
        }
        assert_eq!(turned, Some(turning), "starts that run for {run_us} us");
        assert_eq!(
            [
                starts[turning - 2] - starts[0],
                starts[turning - 1] - starts[0]
            ],
            [inside_us, 63 * S],
            "starts that run for {run_us} us: the last start inside the grace and the first past it"
        );
    }
}

fn working_policy() -> Policy {
    let terms = Terms {
        backoff_us: BACKOFF_US,
        cap_us: BACKOFF_CAP_US,
        run_behind_us: S,
        start_us: S,
        tries: PUBLISH_TRIES,
    };
    Policy::new(terms, None).unwrap()
}

#[test]
fn an_agent_s_restart_begins_the_clock_anew_80_s_behind_its_first_sync_at_starts_of_8_s() {
    let (mut core, mut keeper) = (
        Core::new(working_policy(), None, &Source::INITIAL).unwrap(),
        Unpublished::new(),
    );
    let (mut old, mut new) = (agent(), agent());
    turn(&mut old, 0, Some(&named()), &[]);
    let (mut starts, mut now) = (Vec::new(), S);
    let (mut ran_on, mut restarted) = (Vec::new(), Vec::new());
    for number in 1..=14 {
        let Some(Output::Start {
            incarnation,
            ended,
            unsettled: _,
        }) = core.step(Event::Tick { now_us: now })
        else {
            panic!("a tick at a backoff's end starts the next incarnation");
        };
        let starting = Status {
            incarnation,
            ended,
            ..status(1, Phase::Starting)
        };
        match number {
            ..=9 => {
                turn(&mut old, now, None, &[starting]);
                ran_on.push(old.healthy(now));
            }
            _ => {
                turn(&mut new, now, None, &[starting]);
                restarted.push(new.healthy(now));
            }
        }
        if number == 9 {
            turn(&mut new, now, Some(&named()), &[]);
        }
        starts.push(now);
        let rerun = Some(Ended::Rerun);
        let Some(Output::Wake { at_us }) =
            keeper.end(&mut core, incarnation, now + 8 * S, rerun, None)
        else {
            panic!("the end of the running incarnation starts a backoff");
        };
        now = at_us;
    }
    assert_eq!(
        [starts[5], starts[8], starts[9], starts[13]],
        [64 * S, 112 * S, 128 * S, 192 * S],
        "the sixth start, the new agent's first sync, and the first and the fifth start it takes"
    );
    assert_eq!(
        ran_on,
        [true, true, true, true, true, false, false, false, false],
        "the agent that ran on reads unhealthy from the sixth start, 63 s behind the first"
    );
    assert_eq!(
        restarted,
        [true, true, true, true, false],
        "the new agent reads unhealthy at the fifth start it takes, 64 s behind the first of them"
    );
}

#[test]
fn a_replay_a_refused_sync_and_a_bumped_attempt_count_leave_a_turned_clock_turned() {
    let rerun = Some(Ended::Rerun);
    let mut agent = after_starts(9);
    let replays = [
        start(9, Phase::Starting, rerun),
        start(3, Phase::Starting, rerun),
        status(1, Phase::Serving),
    ];
    turn(&mut agent, 100 * S, None, &replays);
    assert!(!agent.healthy(100 * S), "a replay renewed");

    let unplaced = Inputs {
        sync: Some(Synced {
            records: &[record(1, 11, Some(14))],
            directory: &directory(2, &[]),
        }),
        clock: clock(110 * S),
        ..Inputs::NONE
    };
    let out = agent.turn(110 * S, unplaced);
    assert_eq!(
        out.refused,
        [WatchRefusal::Placement],
        "the detector refuses the sync"
    );
    let bumped = [ShardRecord {
        attempts: 3,
        ..record(1, OWN, Some(11))
    }];
    turn(&mut agent, 120 * S, Some(&bumped), &[]);
    turn(
        &mut agent,
        125 * S,
        None,
        &[start(10, Phase::Starting, rerun)],
    );
    assert!(
        !agent.healthy(125 * S),
        "a start behind a refused sync and a bumped attempt count renewed"
    );
}

#[test]
fn a_change_of_the_active_volume_ends_the_clock_and_the_role_s_return_begins_a_new_one() {
    let rerun = Some(Ended::Rerun);
    let other = VolumeId::new("vol-ee").unwrap();
    let mut agent = after_starts(9);
    assert!(!agent.healthy(90 * S), "turned at 80 s");
    turn(&mut agent, 150 * S, Some(&named_on(other)), &[]);
    assert!(
        agent.healthy(150 * S + GRACE),
        "the turned clock went with its role, and the other volume's role waits from 150 s"
    );
    assert!(!agent.healthy(150 * S + GRACE + 1));
    turn(&mut agent, 220 * S, Some(&named_on(other)), &[]);
    turn(&mut agent, 230 * S, Some(&named()), &[]);
    for (at, number) in [(235, 10), (245, 11)] {
        let starting = start(number, Phase::Starting, rerun);
        turn(&mut agent, at * S, None, &[starting]);
    }
    assert!(
        agent.healthy(245 * S + GRACE),
        "start 11, at 245 s, comes 15 s behind the sync at 230 s that names the role again"
    );
    assert!(!agent.healthy(245 * S + GRACE + 1));
    turn(
        &mut agent,
        291 * S,
        None,
        &[start(12, Phase::Starting, rerun)],
    );
    assert!(
        !agent.healthy(291 * S),
        "start 12 comes 61 s behind the sync at 230 s, where the standing incarnation counted"
    );
}

#[test]
fn a_standby_whose_waits_ended_eight_times_keeps_its_whole_grace_when_it_takes_over() {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&[record(1, 12, Some(OWN))]), &[]);
    for number in 1..=9_u64 {
        let at = number * 10 * S;
        turn(
            &mut agent,
            at,
            None,
            &[start(number, Phase::Starting, None)],
        );
        let waiting = start(number, Phase::Standby, None);
        turn(&mut agent, at + 5 * S, None, &[waiting]);
    }
    turn(&mut agent, 99 * S, None, &[start(9, Phase::Standby, None)]);
    turn(&mut agent, 100 * S, Some(&named()), &[]);
    assert!(
        agent.healthy(99 * S + GRACE),
        "one grace behind the ninth wait's last status, at 99 s"
    );
    assert!(!agent.healthy(99 * S + GRACE + 1));
    let rerun = start(10, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 110 * S, None, &[rerun]);
    assert!(
        agent.healthy(110 * S + GRACE),
        "the owner's second start: the eight waits that ended were no starts of its role"
    );
    turn(
        &mut agent,
        130 * S,
        None,
        &[start(10, Phase::Serving, None)],
    );
    assert!(agent.healthy(130 * S + GRACE), "the takeover serves");
}

#[test]
fn the_incarnation_that_stands_when_a_sync_first_names_this_host_owner_counts_once() {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&[record(1, 12, Some(OWN))]), &[]);
    turn(&mut agent, 90 * S, None, &[start(9, Phase::Standby, None)]);
    turn(&mut agent, 100 * S, Some(&named()), &[]);
    turn(&mut agent, 105 * S, Some(&named()), &[]);
    let second = start(10, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 170 * S, None, &[second]);
    assert!(
        agent.healthy(170 * S + GRACE),
        "start 10, at 170 s, is the second start: the standing one counted once, at 100 s"
    );
    assert!(!agent.healthy(170 * S + GRACE + 1));
    let third = start(11, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 180 * S, None, &[third]);
    assert!(
        !agent.healthy(180 * S),
        "start 11 is the third, 80 s behind the sync at 100 s"
    );
}

/// A final `Parked` or `Closing` row keeps the agent healthy through `GRACE` after receipt. The agent reads
/// unhealthy one microsecond later.
#[test]
fn a_row_left_by_a_final_stop_a_supervisor_that_is_down_or_a_launch_that_fails_reads_silent_one_grace_later()
 {
    let rerun = Some(Ended::Rerun);
    for phase in [Phase::Closing, Phase::Parked] {
        let left = |incarnation| Status {
            incarnation,
            ..status(1, phase)
        };
        let started = |core: &mut Core, now_us| match core.step(Event::Tick { now_us }) {
            Some(Output::Start { incarnation, .. }) => incarnation,
            other => panic!("a tick with no child running starts one: {other:?}"),
        };

        let (mut core, mut keeper) = (
            Core::new(working_policy(), None, &Source::INITIAL).unwrap(),
            Unpublished::new(),
        );
        let mut stopped = agent();
        turn(&mut stopped, 0, Some(&named()), &[]);
        let incarnation = started(&mut core, S);
        turn(&mut stopped, 10 * S, None, &[left(incarnation)]);
        assert_eq!(core.step(Event::Stop), Some(Output::Forward));
        let ended = keeper.end(&mut core, incarnation, 11 * S, Some(Ended::Stopped), None);
        assert_eq!(ended, Some(Output::Exit));
        assert_eq!(core.step(Event::Tick { now_us: 100 * S }), None);
        assert!(stopped.healthy(10 * S + GRACE), "{phase:?}: a final stop");
        assert!(
            !stopped.healthy(10 * S + GRACE + 1),
            "{phase:?}: a final stop"
        );

        let mut down = agent();
        turn(&mut down, 0, Some(&named()), &[]);
        let incarnation = started(
            &mut Core::new(working_policy(), None, &Source::INITIAL).unwrap(),
            S,
        );
        turn(&mut down, 10 * S, None, &[left(incarnation)]);
        assert!(down.healthy(10 * S + GRACE), "{phase:?}: no supervisor");
        assert!(
            !down.healthy(10 * S + GRACE + 1),
            "{phase:?}: no supervisor"
        );

        let (mut core, mut keeper) = (
            Core::new(working_policy(), None, &Source::INITIAL).unwrap(),
            Unpublished::new(),
        );
        let mut unlaunched = agent();
        turn(&mut unlaunched, 0, Some(&named()), &[]);
        let mut incarnation = started(&mut core, S);
        turn(&mut unlaunched, 10 * S, None, &[left(incarnation)]);
        let mut now = 11 * S;
        for _ in 0..12 {
            let Some(Output::Wake { at_us }) = keeper.end(&mut core, incarnation, now, rerun, None)
            else {
                panic!("an end of the child the core holds starts a backoff");
            };
            now = at_us;
            incarnation = started(&mut core, now);
        }
        assert!(now > 10 * S + GRACE, "the launches fail past the grace");
        assert!(
            unlaunched.healthy(10 * S + GRACE),
            "{phase:?}: launches that fail"
        );
        assert!(
            !unlaunched.healthy(10 * S + GRACE + 1),
            "{phase:?}: launches that fail"
        );

        let mut new = agent();
        turn(&mut new, 200 * S, Some(&named()), &[left(incarnation)]);
        assert!(
            new.healthy(200 * S + GRACE),
            "{phase:?}: a new agent that takes the row at its first sync, at 200 s"
        );
        assert!(
            !new.healthy(200 * S + GRACE + 1),
            "{phase:?}: the row gained more than one grace behind the agent's restart"
        );
    }
}

fn named_on(volume: VolumeId) -> [ShardRecord; 1] {
    [ShardRecord {
        active: volume,
        ..record(1, OWN, Some(11))
    }]
}

#[test]
fn a_status_of_another_shard_on_the_volume_neither_moves_the_role_s_clock_nor_counts_as_its_start()
{
    let rerun = Some(Ended::Rerun);
    let foreign = |number| Status {
        shard: status(7, Phase::Starting).shard,
        ..start(number, Phase::Starting, rerun)
    };

    let mut newer = after_starts(9);
    turn(&mut newer, 150 * S, None, &[foreign(10)]);
    turn(
        &mut newer,
        165 * S,
        None,
        &[start(11, Phase::Starting, rerun)],
    );
    assert!(
        !newer.healthy(165 * S),
        "the role's start at 165 s took the clock of the other shard's status at 150 s"
    );

    let mut older = after_starts(9);
    let other = VolumeId::new("vol-ee").unwrap();
    turn(&mut older, 150 * S, Some(&named_on(other)), &[]);
    turn(&mut older, 220 * S, Some(&named_on(other)), &[]);
    turn(&mut older, 225 * S, None, &[foreign(10)]);
    turn(&mut older, 230 * S, Some(&named()), &[]);
    for (at, number) in [(280, 11), (295, 12), (300, 13)] {
        let starting = start(number, Phase::Starting, rerun);
        turn(&mut older, at * S, None, &[starting]);
    }
    assert!(
        older.healthy(300 * S + GRACE),
        "the other shard's incarnation that stood at the sync at 230 s counted as the role's start"
    );

    let mut standing = agent();
    turn(&mut standing, 0, Some(&[record(1, 12, Some(OWN))]), &[]);
    turn(&mut standing, 10 * S, None, &[foreign(1)]);
    turn(&mut standing, 20 * S, Some(&named()), &[]);
    for number in 2..=8_u64 {
        let starting = start(number, Phase::Starting, rerun);
        turn(&mut standing, (number + 1) * 10 * S, None, &[starting]);
    }
    assert!(
        standing.healthy(90 * S + GRACE),
        "start 8, at 90 s, comes one grace behind start 2, the role's first, at 30 s"
    );
    assert!(!standing.healthy(90 * S + GRACE + 1));
    turn(
        &mut standing,
        100 * S,
        None,
        &[start(9, Phase::Starting, rerun)],
    );
    assert!(!standing.healthy(100 * S), "start 9, at 100 s");
}

#[test]
fn a_serving_status_of_a_volume_the_record_no_longer_names_active_leaves_the_active_volume_s_clock_running()
 {
    let rerun = Some(Ended::Rerun);
    let other = VolumeId::new("vol-ee").unwrap();
    let on_other = |number, phase| Status {
        volume: other,
        ..start(number, phase, rerun)
    };
    let mut agent = after_starts(9);
    turn(&mut agent, 100 * S, Some(&named_on(other)), &[]);
    turn(&mut agent, 105 * S, None, &[on_other(20, Phase::Starting)]);
    turn(
        &mut agent,
        110 * S,
        None,
        &[start(9, Phase::Serving, rerun)],
    );
    turn(&mut agent, 120 * S, None, &[on_other(21, Phase::Starting)]);
    turn(&mut agent, 166 * S, None, &[on_other(22, Phase::Starting)]);
    assert!(
        !agent.healthy(166 * S),
        "the active volume's third start comes 61 s behind its first, at 105 s"
    );

    turn(&mut agent, 170 * S, None, &[on_other(22, Phase::Serving)]);
    assert!(agent.healthy(170 * S + GRACE), "the active volume serves");
    assert!(!agent.healthy(170 * S + GRACE + 1));
    for (at, number) in [(180, 23), (190, 24), (240, 25)] {
        turn(
            &mut agent,
            at * S,
            None,
            &[on_other(number, Phase::Starting)],
        );
    }
    assert!(
        agent.healthy(240 * S + GRACE),
        "start 25, at 240 s, comes one grace behind start 23, the first behind the served tenure"
    );
    turn(&mut agent, 241 * S, None, &[on_other(26, Phase::Starting)]);
    assert!(!agent.healthy(241 * S), "start 26, at 241 s");
}

#[test]
fn a_serving_status_that_names_no_tenure_leaves_the_clock_running() {
    let fault = Some(Ended::Fault);
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[]);
    let untenured = |number| Status {
        tenure: None,
        ..start(number, Phase::Serving, fault)
    };
    for number in 1..=7_u64 {
        let at = number * 10 * S;
        turn(
            &mut agent,
            at,
            None,
            &[start(number, Phase::Starting, fault)],
        );
        turn(&mut agent, at + 5 * S, None, &[untenured(number)]);
    }
    assert!(
        agent.healthy(75 * S + GRACE),
        "the seventh start's last status, at 75 s, renews the clock"
    );
    assert!(!agent.healthy(75 * S + GRACE + 1));
    turn(
        &mut agent,
        80 * S,
        None,
        &[start(8, Phase::Starting, fault)],
    );
    turn(&mut agent, 85 * S, None, &[untenured(8)]);
    assert!(
        !agent.healthy(85 * S),
        "a Serving status that names no tenure began the clock anew"
    );

    turn(&mut agent, 100 * S, None, &[start(8, Phase::Serving, None)]);
    for (at, number) in [(110, 9), (120, 10)] {
        let starting = start(number, Phase::Starting, fault);
        turn(&mut agent, at * S, None, &[starting]);
    }
    assert!(
        agent.healthy(120 * S + GRACE),
        "start 10, at 120 s, is the second behind the Serving status that names a tenure"
    );
    turn(
        &mut agent,
        171 * S,
        None,
        &[start(11, Phase::Starting, fault)],
    );
    assert!(
        !agent.healthy(171 * S),
        "start 11 comes 61 s behind start 9, the first behind the served tenure"
    );
}

#[test]
fn the_clock_ends_when_a_sync_no_longer_names_this_host_owner_and_the_takeover_begins_a_new_one() {
    let mut agent = after_starts(9);
    turn(&mut agent, 100 * S, Some(&[record(1, 12, Some(OWN))]), &[]);
    for second in (105..=200_u64).step_by(5) {
        let waiting = start(9, Phase::Standby, None);
        turn(&mut agent, second * S, None, &[waiting]);
    }
    turn(&mut agent, 201 * S, Some(&named()), &[]);
    assert!(
        agent.healthy(200 * S + GRACE),
        "one grace behind the wait's last status, at 200 s"
    );
    assert!(!agent.healthy(200 * S + GRACE + 1));
    for number in 10..=15_u64 {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, (number + 11) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(260 * S + GRACE),
        "start 15, at 260 s, comes 59 s behind the sync at 201 s, where the standing incarnation counted"
    );
    assert!(!agent.healthy(260 * S + GRACE + 1));
    let starting = start(16, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 270 * S, None, &[starting]);
    assert!(!agent.healthy(270 * S), "start 16, at 270 s");
}

#[test]
fn a_replacement_volume_begins_its_own_clock_and_counts_its_starts_whatever_their_numbers() {
    let rerun = Some(Ended::Rerun);
    let other = VolumeId::new("vol-ee").unwrap();
    let on_other = |number| Status {
        volume: other,
        ..start(number, Phase::Starting, rerun)
    };
    for back in [0, 5] {
        let mut first = after_starts(8);
        turn(&mut first, 100 * S, Some(&named_on(other)), &[]);
        turn(&mut first, 110 * S, None, &[on_other(8 - back)]);
        assert!(
            first.healthy(110 * S + GRACE),
            "number {}: the replacement volume's first start has its own grace",
            8 - back
        );
        assert!(!first.healthy(110 * S + GRACE + 1));
        turn(&mut first, 120 * S, None, &[on_other(9 - back)]);
        turn(&mut first, 171 * S, None, &[on_other(10 - back)]);
        assert!(
            !first.healthy(171 * S),
            "number {}: the replacement volume's third start, 61 s behind its first",
            10 - back
        );

        let mut standing = after_starts(7);
        turn(&mut standing, 80 * S, None, &[on_other(7 - back)]);
        turn(&mut standing, 90 * S, Some(&named_on(other)), &[]);
        turn(&mut standing, 100 * S, None, &[on_other(20)]);
        assert!(
            standing.healthy(100 * S + GRACE),
            "number {}: the start at 100 s is the second behind the standing one",
            7 - back
        );
        turn(&mut standing, 151 * S, None, &[on_other(21)]);
        assert!(
            !standing.healthy(151 * S),
            "number {}: the sync at 90 s counted no start",
            7 - back
        );
    }
}

#[test]
fn one_shard_s_clock_and_its_reset_leave_another_shard_s_as_they_stand() {
    let rerun = Some(Ended::Rerun);
    let both = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let serving = [status(1, Phase::Serving), status(2, Phase::Serving)];
    let mut agent = agent();
    turn(&mut agent, 0, Some(&both), &serving);
    for number in 1..=9_u64 {
        let starting = start(number, Phase::Starting, rerun);
        turn(&mut agent, number * 10 * S, None, &[starting, serving[1]]);
    }
    for second in 91..=140_u64 {
        turn(&mut agent, second * S, None, &[serving[1]]);
    }
    assert!(
        !agent.healthy(140 * S),
        "shard 2's Serving statuses began shard 1's clock anew"
    );

    let second = |number: u64| Status {
        incarnation: Incarnation::new(serving[1].incarnation.get() + number).unwrap(),
        ended: rerun,
        ..status(2, Phase::Starting)
    };
    let mut agent = self::agent();
    turn(&mut agent, 0, Some(&both), &[]);
    for number in 1..=5_u64 {
        let starting = [start(number, Phase::Starting, rerun), second(number)];
        turn(&mut agent, number * 10 * S, None, &starting);
    }
    assert!(
        agent.healthy(50 * S + GRACE),
        "each shard's fifth start, at 50 s, renews its clock"
    );
    assert!(!agent.healthy(50 * S + GRACE + 1));
}

#[test]
fn a_start_counts_at_the_first_status_the_agent_takes_of_it_whatever_its_phase() {
    let phases = [Phase::Recovering, Phase::Closing, Phase::Parked];
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[status(1, Phase::Serving)]);
    for number in 1..=9_u64 {
        let phase = phases[(number % 3) as usize];
        let first = start(number, phase, Some(Ended::Rerun));
        turn(&mut agent, number * 10 * S, None, &[first]);
    }
    assert!(
        !agent.healthy(90 * S),
        "the ninth start's Recovering status, at 90 s: a start whose first status is no Starting one counted as none"
    );
}

#[test]
fn a_living_park_behind_a_turned_clock_reads_unhealthy_for_the_last_0_7_s_of_a_3_7_s_gap() {
    let (gap, first) = (3_700_000, 200 * S);
    let parked = start(9, Phase::Parked, Some(Ended::Refused));
    let mut agent = after_starts(9);
    turn(&mut agent, first, None, &[parked]);
    for step in 1..=40_u64 {
        let (last, next) = (first + (step - 1) * gap, first + step * gap);
        assert!(
            agent.healthy(last + STALE_US),
            "the row stands aside for 3 s behind its receipt"
        );
        assert!(
            !agent.healthy(last + STALE_US + 1),
            "the grace behind the first start's receipt, at 10 s, ended at 70 s"
        );
        assert!(!agent.healthy(next - 1), "0.7 s later");
        turn(&mut agent, next, None, &[parked]);
        assert!(agent.healthy(next), "at the next publication");
    }

    let mut falls = 0;
    for window in [S, 2 * S, 3 * S] {
        for offset in (0..window).step_by(100_000) {
            let mut agent = after_starts(9);
            let (mut receipt, mut beat, mut last) = (first, first + offset, true);
            while beat < first + 100 * S {
                while receipt <= beat {
                    turn(&mut agent, receipt, None, &[parked]);
                    receipt += gap;
                }
                let bit = agent.healthy(beat);
                assert!(
                    last || bit,
                    "two heartbeats in a row, {window} us apart, carry a false bit at {beat} us"
                );
                falls += u32::from(!bit);
                (last, beat) = (bit, beat + window);
            }
        }
    }
    assert!(falls > 0, "some heartbeat falls in the 0.7 s");
}

#[test]
fn a_serving_status_replaced_in_the_cell_ahead_of_the_agent_s_take_leaves_the_clock_turned() {
    for take_serving in [false, true] {
        let (mut core, mut keeper) = (
            Core::new(working_policy(), None, &Source::INITIAL).unwrap(),
            Unpublished::new(),
        );
        let cell = StatusCell::default();
        let mut agent = agent();
        turn(&mut agent, 0, Some(&named()), &[]);
        let mut running = None;
        for number in 1..=9_u64 {
            let now = number * 10 * S;
            let Some(Output::Start {
                incarnation,
                ended,
                unsettled: _,
            }) = core.step(Event::Tick { now_us: now })
            else {
                panic!("a tick behind a backoff's end starts the next incarnation");
            };
            let starting = Status {
                incarnation,
                ended,
                ..status(1, Phase::Starting)
            };
            assert!(cell.publish(starting));
            assert_eq!(core.step(Event::status(&starting)), None);
            turn(&mut agent, now, None, &[cell.take().unwrap()]);
            if number < 9 {
                let wake = keeper.end(&mut core, incarnation, now, Some(Ended::Rerun), None);
                assert!(matches!(wake, Some(Output::Wake { .. })), "{wake:?}");
            }
            running = Some(incarnation);
        }
        assert!(
            !agent.healthy(90 * S),
            "turned at the eighth start, at 80 s"
        );
        let incarnation = running.unwrap();
        let serving = Status {
            incarnation,
            ..status(1, Phase::Serving)
        };
        let withdrawn = Status {
            incarnation,
            ..status(1, Phase::Withdrawn)
        };
        assert!(cell.publish(serving));
        assert_eq!(core.step(Event::status(&serving)), None);
        if take_serving {
            turn(&mut agent, 95 * S, None, &[cell.take().unwrap()]);
        }
        assert!(cell.publish(withdrawn));
        assert_eq!(core.step(Event::status(&withdrawn)), None);
        let taken = cell.take().unwrap();
        assert_eq!(taken, withdrawn, "the take returns the later status");
        assert_eq!(cell.take(), None, "the Serving status is never taken");
        turn(&mut agent, 96 * S, None, &[taken]);
        let wake = keeper.end(&mut core, incarnation, 97 * S, Some(Ended::Rerun), None);
        let first = Some(Output::Wake {
            at_us: 97 * S + BACKOFF_US,
        });
        assert_eq!(wake, first, "the supervisor read the published Serving");
        let Some(Output::Start {
            incarnation,
            ended,
            unsettled: _,
        }) = core.step(Event::Tick { now_us: 100 * S })
        else {
            panic!("a tick behind the backoff's end starts the next incarnation");
        };
        let starting = Status {
            incarnation,
            ended,
            ..status(1, Phase::Starting)
        };
        turn(&mut agent, 100 * S, None, &[starting]);
        assert_eq!(
            agent.healthy(100 * S),
            take_serving,
            "only a Serving status the agent took begins the clock anew"
        );
    }
}

fn later_start() -> Result<(), &'static str> {
    match after_starts(9).healthy(90 * S) {
        false => Ok(()),
        true => Err("a start more than one grace behind the first renewed the silence clock"),
    }
}

fn stale_row() -> Result<(), &'static str> {
    for phase in [Phase::Parked, Phase::Closing] {
        let mut gone = agent();
        turn(&mut gone, 0, Some(&named()), &[status(1, phase)]);
        if !gone.healthy(GRACE) || gone.healthy(GRACE + 1) {
            return Err("a stale Parked or Closing row was exempt from silence");
        }
    }
    Ok(())
}

#[test]
fn the_grace_counts_from_the_first_unserved_start_and_a_stale_parked_or_closing_row_is_silent() {
    assert_eq!((later_start(), stale_row()), (Ok(()), Ok(())));
}

#[test]
fn control_a_rule_that_renews_at_every_status_and_exempts_a_parked_or_closing_row_at_any_age_fails_both()
 {
    let read = planted("unbounded", || (later_start(), stale_row(), fired()));
    let later = Err("a start more than one grace behind the first renewed the silence clock");
    let stale = Err("a stale Parked or Closing row was exempt from silence");
    assert_eq!(read, (later, stale, true));
}

/// Each `Parked` receipt renews the host's grace interval; the host becomes unhealthy when the last receipt's
/// age exceeds `GRACE`.
#[test]
fn a_park_that_publishes_3_7_s_apart_reads_healthy_between_its_publications() {
    let gap = 3_700_000;
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[status(1, Phase::Serving)]);
    for step in 1..=60_u64 {
        let at = step * gap;
        assert!(agent.healthy(at - 1), "3.7 s behind the last publication");
        turn(&mut agent, at, None, &[status(1, Phase::Parked)]);
    }
    assert!(
        agent.healthy(60 * gap + GRACE),
        "one grace behind the last publication, at 222 s"
    );
    assert!(!agent.healthy(60 * gap + GRACE + 1));
}

/// The record of shard 1 under host 11 at attempt 2, with this host its standby: the tenure that a nomination of
/// `gains` aims at.
fn prior() -> ShardRecord {
    record(1, 11, Some(OWN))
}

/// The record that names this host owner `attempts` attempts above `prior`, with its standby on host 12.
fn above(attempts: u32) -> ShardRecord {
    ShardRecord {
        attempts: prior().attempts + attempts,
        ..record(1, OWN, Some(12))
    }
}

/// The tenure of `epoch` in `prior`'s generation. An attempt activates the epoch of twice its number, and each
/// case writes that epoch out, so no status takes it from the conversion that the rule reads a target by.
fn tenure_at(epoch: u32) -> (ShardGeneration, ActivatedEpoch) {
    (prior().generation, ActivatedEpoch::new(epoch).unwrap())
}

/// An agent whose host stands by under `prior`, with its nomination of that tenure sent where `witnessed`. It
/// takes each status of `ahead` in a turn of its own and reads `gained` at the sync behind them.
fn gains(witnessed: bool, ahead: &[Status], gained: ShardRecord) -> Agent {
    let waiting = [status(1, Phase::Standby)];
    let mut agent = match witnessed {
        true => nominated(&[prior()], &waiting).0,
        false => {
            let mut agent = agent();
            turn(&mut agent, 0, Some(&[prior()]), &waiting);
            agent
        }
    };
    for (at, status) in (41..).zip(ahead) {
        turn(&mut agent, at, None, std::slice::from_ref(status));
    }
    turn(&mut agent, 50, Some(&[gained]), &[]);
    agent
}

fn taken_over(witnessed: bool, attempts: u32) -> Agent {
    gains(witnessed, &[], above(attempts))
}

/// The health bit at the hold of the start `number`, which the agent takes at 60.
fn healthy_at_a_hold(agent: &mut Agent, number: u64) -> bool {
    let held = start(number, Phase::Starting, Some(Ended::Held));
    turn(agent, 60, None, &[held]);
    agent.healthy(60)
}

#[test]
fn a_host_that_took_a_shard_over_at_its_own_nomination_reads_healthy_over_it_until_it_serves() {
    let mut agent = taken_over(true, 1);
    let held = start(1, Phase::Starting, Some(Ended::Held));
    turn(&mut agent, 60, None, &[held]);
    assert!(
        agent.healthy(60),
        "a hold behind a takeover that has not served"
    );
    assert!(agent.healthy(60 + 10 * GRACE), "a silence behind it");
    for (number, at) in [(2, 70), (3, 80 + GRACE)] {
        let starting = start(number, Phase::Starting, Some(Ended::Fault));
        turn(&mut agent, at, None, &[starting]);
    }
    assert!(agent.healthy(80 + GRACE), "its third start past the grace");

    turn(
        &mut agent,
        90 + GRACE,
        None,
        &[start(3, Phase::Serving, Some(Ended::Fault))],
    );
    let again = start(4, Phase::Starting, Some(Ended::Held));
    turn(&mut agent, 100 + GRACE, None, &[again]);
    assert!(
        !agent.healthy(100 + GRACE),
        "a hold behind the tenure it served"
    );
}

#[test]
fn a_host_named_owner_with_no_nomination_of_its_own_for_that_tenure_is_read_as_any_owner() {
    let next = ShardRecord {
        generation: ShardGeneration::new(prior().generation.get() + 1).unwrap(),
        ..above(2)
    };
    for (witnessed, gained) in [(false, above(1)), (false, above(2)), (true, next)] {
        let (generation, attempts) = (gained.generation.get(), gained.attempts);
        let mut agent = gains(witnessed, &[], gained);
        assert!(
            !healthy_at_a_hold(&mut agent, 1),
            "nominated {witnessed} at generation 3 and attempt 2, gained at {generation} and {attempts}"
        );
    }
}

/// The takeover's write and each later start's bump raise the attempt by one, so an agent that first reads its
/// host as owner behind one bump or two reads the record two or three attempts above its nomination.
#[test]
fn a_host_that_first_reads_its_takeover_two_or_three_attempts_above_its_nomination_reads_healthy_until_it_serves()
 {
    let read = [(2, 8), (3, 10)].map(|(attempts, epoch)| {
        let mut agent = taken_over(true, attempts);
        let held = healthy_at_a_hold(&mut agent, 1);
        let silent = agent.healthy(60 + 10 * GRACE);
        let served = Status {
            tenure: Some(tenure_at(epoch)),
            ..start(2, Phase::Serving, Some(Ended::Held))
        };
        turn(&mut agent, 70, None, &[served]);
        let again = start(3, Phase::Starting, Some(Ended::Held));
        turn(&mut agent, 80, None, &[again]);
        (held, silent, agent.healthy(80))
    });
    assert_eq!(
        read,
        [(true, true, false); 2],
        "at a hold that has not served, ten graces behind it, and at a hold behind a served tenure"
    );
}

/// A turn takes its sync ahead of its statuses, so the `Serving` status arrives in a turn ahead of the first
/// read.
#[test]
fn a_host_that_served_its_takeover_ahead_of_its_agent_s_first_read_is_read_as_any_owner() {
    let read = [1, 2].map(|attempts| {
        let served = Status {
            tenure: Some(tenure_at(6)),
            ..status(1, Phase::Serving)
        };
        let mut agent = gains(true, &[served], above(attempts));
        healthy_at_a_hold(&mut agent, 1)
    });
    assert_eq!(
        read,
        [false, false],
        "the first read one and two attempts above the nomination"
    );
}

#[test]
fn a_takeover_that_published_its_tenure_while_recovering_and_never_served_keeps_its_mark() {
    let recovering = Status {
        tenure: Some(tenure_at(6)),
        ..status(1, Phase::Recovering)
    };
    let mut agent = gains(true, &[recovering], above(2));
    assert!(
        healthy_at_a_hold(&mut agent, 1),
        "a hold behind a takeover whose tenure a Recovering status named"
    );
}

/// The host serves at attempt 2, whose tenure names epoch 4, and nominates the tenure of attempt 3: the served
/// tenure is below the nomination's, and its epoch is above the nomination's attempt.
#[test]
fn a_host_that_served_the_shard_below_its_nomination_s_target_and_took_it_back_carries_the_mark() {
    let mut agent = agent();
    let owned = [record(1, OWN, Some(11))];
    turn(&mut agent, 0, Some(&owned), &[status(1, Phase::Serving)]);
    let transferred = [ShardRecord {
        attempts: 3,
        ..prior()
    }];
    let waiting = [start(1, Phase::Standby, None)];
    turn(&mut agent, 0, Some(&transferred), &waiting);
    let sent: Vec<u32> = (nominations(&nominate(&mut agent)).iter())
        .map(|(_, target, _)| target.attempts)
        .collect();
    assert_eq!(sent, [3], "premise: the nomination of attempt 3 is sent");
    turn(&mut agent, 50, Some(&[above(3)]), &[]);
    assert!(
        healthy_at_a_hold(&mut agent, 2),
        "a hold behind a takeover read at attempt 5, with attempt 2 served ahead of the nomination"
    );
}

#[test]
fn a_served_tenure_outlasts_the_status_of_a_later_start_at_a_later_tenure() {
    let served = Status {
        tenure: Some(tenure_at(6)),
        ..status(1, Phase::Serving)
    };
    let recovering = Status {
        tenure: Some(tenure_at(8)),
        ..start(1, Phase::Recovering, Some(Ended::Fault))
    };
    let mut agent = gains(true, &[served, recovering], above(2));
    assert!(
        !healthy_at_a_hold(&mut agent, 2),
        "a hold behind a served takeover whose next start published a later tenure"
    );
}

/// A later incarnation of the volume serves another shard, or this one at the target's own tenure or in the next
/// generation. The two services come behind the nomination, on its two sides, or ahead of it.
#[test]
fn a_served_tenure_above_the_nomination_outlasts_each_later_service_of_the_volume() {
    let serving = |number, shard, tenure| Status {
        shard: status(shard, Phase::Serving).shard,
        tenure: Some(tenure),
        ..start(number, Phase::Serving, None)
    };
    let own = |number| serving(number, 1, tenure_at(6));
    let waiting = |number| start(number, Phase::Standby, None);
    let next = ShardGeneration::new(prior().generation.get() + 1).unwrap();
    let later = [
        (7, tenure_at(8)),
        (1, tenure_at(4)),
        (1, (next, tenure_at(8).1)),
    ];
    let read = later.map(|(shard, tenure)| {
        let other = |number| serving(number, shard, tenure);
        [
            (vec![waiting(0)], vec![own(1), other(2)]),
            (vec![own(0), waiting(1)], vec![other(2)]),
            (vec![own(0), other(1), waiting(2)], vec![]),
        ]
        .map(|(ahead, behind)| {
            let (mut agent, sent) = nominated(&[prior()], &ahead);
            assert_eq!(nominations(&sent).len(), 1, "premise: it is sent");
            turn(&mut agent, 45, None, &behind);
            turn(&mut agent, 50, Some(&[above(2)]), &[]);
            healthy_at_a_hold(&mut agent, 3)
        })
    });
    assert_eq!(
        read, [[false; 3]; 3],
        "a hold behind a takeover that served, by the later service and by where the two came"
    );
}

/// The volume serves attempt 6, a store is erased, and a takeover at attempt 3 of the same shard, volume and
/// generation never serves. The first arm erases the volume's own store, and the second another volume's.
#[test]
fn a_tenure_served_ahead_of_its_store_s_erasure_bars_no_mark_behind_it() {
    let served = Status {
        tenure: Some(tenure_at(12)),
        ..status(1, Phase::Serving)
    };
    let read = [served.volume, status(2, Phase::Serving).volume].map(|erased| {
        let mut agent = agent();
        turn(&mut agent, 0, Some(&[above(4)]), &[served]);
        agent.erased(erased);
        let waiting = [start(1, Phase::Standby, None)];
        turn(&mut agent, 0, Some(&[prior()]), &waiting);
        let sent = nominations(&nominate(&mut agent));
        assert_eq!(sent.len(), 1, "premise: the nomination is sent");
        turn(&mut agent, 50, Some(&[above(1)]), &[]);
        healthy_at_a_hold(&mut agent, 2)
    });
    assert_eq!(read, [true, false], "a hold behind the takeover");
}

/// The rule reads a target of attempt zero, which no takeover aims at, as any other: the tenure of epoch 0 is the
/// target's own, and that of epoch 2 is above it.
#[test]
fn a_served_tenure_bars_the_mark_only_above_the_target_s_also_at_a_target_of_attempt_zero() {
    let at_attempt = |attempts, record| ShardRecord { attempts, ..record };
    let read = [0, 2].map(|epoch| {
        let served = Status {
            tenure: Some(tenure_at(epoch)),
            ..status(1, Phase::Serving)
        };
        let waiting = [status(1, Phase::Standby)];
        let (mut agent, sent) = nominated(&[at_attempt(0, prior())], &waiting);
        let sent = nominations(&sent);
        assert_eq!(sent.len(), 1, "premise: the nomination is sent");
        turn(&mut agent, 45, None, &[served]);
        turn(&mut agent, 50, Some(&[at_attempt(2, above(0))]), &[]);
        healthy_at_a_hold(&mut agent, 1)
    });
    assert_eq!(read, [true, false], "served at epoch 0 and at epoch 2");
}

/// The owner bumps its record and then hands the shard to this host by a planned transfer, which leaves the
/// record two attempts above the nomination. The agent reads the record and cannot tell that transfer from a
/// takeover behind a bump, so it marks the role where it still holds the nomination.
#[test]
fn a_transfer_behind_the_owner_s_bump_is_marked_only_while_the_agent_holds_its_nomination() {
    let mut unread = gains(true, &[], above(2));

    let (mut read, _) = nominated(&[prior()], &[status(1, Phase::Standby)]);
    let bumped = [ShardRecord {
        attempts: 3,
        ..prior()
    }];
    let sent = nominations(&turn(&mut read, 45, Some(&bumped), &[]));
    assert!(sent.is_empty(), "premise: no new nomination is sent");
    turn(&mut read, 50, Some(&[above(2)]), &[]);

    assert_eq!(
        [
            healthy_at_a_hold(&mut unread, 1),
            healthy_at_a_hold(&mut read, 1)
        ],
        [true, false],
        "with the gain the first sync behind the nomination, and with the bumped record read in between"
    );
}

#[test]
fn a_takeover_s_mark_goes_with_the_role() {
    let mut agent = taken_over(true, 1);
    let away = [record(1, 12, Some(OWN))];
    turn(&mut agent, 60, Some(&away), &[]);
    let back = [ShardRecord {
        attempts: 4,
        ..record(1, OWN, Some(12))
    }];
    turn(&mut agent, 70, Some(&back), &[]);
    let held = start(1, Phase::Starting, Some(Ended::Held));
    turn(&mut agent, 80, None, &[held]);
    assert!(
        !agent.healthy(80),
        "the record left this host and came back with no nomination of its own"
    );
}

fn sealed(
    agent: &mut Agent,
    now: u64,
    records: Option<&[ShardRecord]>,
    statuses: &[Status],
) -> (Vec<VolumeEntry>, Members) {
    let (entries, host) = sealed_with_host(agent, now, records, statuses);
    (entries, host.producer_missing)
}

fn sealed_with_host(
    agent: &mut Agent,
    now: u64,
    records: Option<&[ShardRecord]>,
    statuses: &[Status],
) -> (Vec<VolumeEntry>, HostState) {
    let placement = placement();
    let listed = directory(1, &placement);
    let sync = records.map(|records| Synced {
        records,
        directory: &listed,
    });
    let inputs = Inputs {
        statuses,
        sync,
        clock: clock(now),
        ..Inputs::NONE
    };
    let out = agent.turn(now, inputs);
    let report = out.report.expect("a report is due");
    let mut reader = Reader::default();
    let read = reader.accept(&report, reader_key).unwrap();
    (read.entries.clone(), read.host)
}

fn short(phase: Phase, ended: Ended) -> VolumeEntry {
    let named = status(1, phase);
    VolumeEntry {
        phase: Some(phase),
        ended: Some(ended),
        ..VolumeEntry::unobserved(named.volume, named.shard)
    }
}

const MISSING: Members = Members::Known { used: 1, limit: 1 };

#[test]
fn a_second_unserved_start_and_a_start_behind_a_held_end_seal_their_phase_and_label_from_the_agent_s_row()
 {
    let mut agent = agent();
    let first = start(1, Phase::Starting, Some(Ended::Rerun));
    let read = sealed(&mut agent, 0, Some(&named()), &[first]);
    assert_eq!(read, (Vec::new(), MISSING), "the first unserved start");

    let second = start(2, Phase::Starting, Some(Ended::Fault));
    let read = sealed(&mut agent, 10 * S, None, &[second]);
    let starting = short(Phase::Starting, Ended::Fault);
    assert_eq!(read, (vec![starting], MISSING), "the second start");
    let read = sealed(&mut agent, 20 * S, None, &[]);
    assert_eq!(
        read,
        (vec![starting], MISSING),
        "10 s behind its status, past the freshness bound"
    );
    let progress = start(2, Phase::Recovering, Some(Ended::Fault));
    let read = sealed(&mut agent, 30 * S, None, &[progress]);
    let recovering = short(Phase::Recovering, Ended::Fault);
    assert_eq!(read, (vec![recovering], MISSING), "its progress");

    let serving = start(2, Phase::Serving, Some(Ended::Fault));
    let read = sealed(&mut agent, 40 * S, None, &[serving]);
    assert!(read.0.is_empty(), "a served tenure: {:?}", read.0);
    let rerun = start(3, Phase::Starting, Some(Ended::Rerun));
    let read = sealed(&mut agent, 50 * S, None, &[rerun]);
    assert!(read.0.is_empty(), "the first start behind it: {:?}", read.0);

    let held = start(4, Phase::Starting, Some(Ended::Held));
    let mut holding = self::agent();
    let read = sealed(&mut holding, 0, Some(&named()), &[held]);
    let behind_a_hold = short(Phase::Starting, Ended::Held);
    assert_eq!(read, (vec![behind_a_hold], MISSING), "a first start");

    let standby = [record(1, 12, Some(OWN))];
    let mut waiting = self::agent();
    let read = sealed(&mut waiting, 0, Some(&standby), &[held]);
    assert!(read.0.is_empty(), "a role this host does not own");
}

fn ended_short(
    number: u64,
    phase: Phase,
    metadata: Option<Metadata>,
    withdrawal: Option<Withdrawal>,
) -> Status {
    let entry = VolumeEntry {
        role: Some(RecordedRole::Owner),
        metadata,
        serving: withdrawal.map(|_| State::Withdrawn),
        withdrawal,
        ..short(phase, Ended::Held)
    };
    Status {
        entry: Some(entry),
        ..start(number, phase, Some(Ended::Held))
    }
}

fn held_short(withdrawal: Option<Withdrawal>) -> Status {
    ended_short(1, Phase::Withdrawn, None, withdrawal)
}

#[test]
fn a_final_status_whose_entry_names_a_suspend_turns_no_bit_and_the_next_start_s_label_turns_it() {
    let starting = start(1, Phase::Starting, Some(Ended::Rerun));
    let mut agent = agent();
    let read = sealed(&mut agent, 0, Some(&named()), &[starting]);
    assert_eq!(read, (Vec::new(), MISSING), "premise: the start");
    assert!(agent.healthy(0), "premise");
    let suspended = held_short(Some(Withdrawal::Suspend));
    let read = sealed(&mut agent, 10 * S, None, &[suspended]);
    assert_eq!(
        read,
        (vec![suspended.entry.unwrap()], MISSING),
        "the entry seals as it was handed over and credits no produced role"
    );
    assert!(
        agent.healthy(10 * S),
        "a start that a suspend held: the host declares nothing"
    );
    let next = start(2, Phase::Starting, Some(Ended::Held));
    turn(&mut agent, 11 * S, None, &[next]);
    assert!(
        !agent.healthy(11 * S),
        "the next start's Starting status carries the label held"
    );

    let mut control = self::agent();
    turn(&mut control, 0, Some(&named()), &[starting]);
    turn(&mut control, 10 * S, None, &[held_short(None)]);
    assert!(
        !control.healthy(10 * S),
        "control: the same end with no withdrawal label holds at its take"
    );

    let serving = start(1, Phase::Serving, Some(Ended::Held));
    let withdrawn = |withdrawal: Option<Withdrawal>| Status {
        phase: Phase::Withdrawn,
        entry: Some(VolumeEntry {
            role: Some(RecordedRole::Owner),
            tenure: serving.tenure,
            serving: Some(State::Withdrawn),
            withdrawal,
            ..VolumeEntry::unobserved(serving.volume, serving.shard)
        }),
        ..serving
    };
    for (withdrawal, bit) in [(Some(Withdrawal::Suspend), true), (None, false)] {
        let mut served = self::agent();
        turn(&mut served, 0, Some(&named()), &[serving]);
        assert!(
            served.healthy(0),
            "premise: a tenure that serves behind a held start"
        );
        turn(&mut served, 10 * S, None, &[withdrawn(withdrawal)]);
        assert_eq!(
            served.healthy(10 * S),
            bit,
            "a serving tenure behind a held start, withdrawn under {withdrawal:?}"
        );
    }
}

#[test]
fn a_suspended_end_behind_a_start_that_declared_leaves_the_bit_false_until_a_start_serves() {
    let mut agent = agent();
    let first = start(1, Phase::Starting, Some(Ended::Rerun));
    turn(&mut agent, 0, Some(&named()), &[first]);
    assert!(agent.healthy(0), "premise");
    let second = start(2, Phase::Starting, Some(Ended::Held));
    turn(&mut agent, 10 * S, None, &[second]);
    assert!(
        !agent.healthy(10 * S),
        "premise: a start behind a held end declares"
    );
    let suspended = ended_short(2, Phase::Withdrawn, None, Some(Withdrawal::Suspend));
    turn(&mut agent, 12 * S, None, &[suspended]);
    assert!(
        !agent.healthy(12 * S),
        "the suspended end of a start that declared leaves the declaration standing"
    );
    let third = start(3, Phase::Starting, Some(Ended::Held));
    turn(&mut agent, 13 * S, None, &[third]);
    assert!(!agent.healthy(13 * S), "the start behind it");
    let serving = start(3, Phase::Serving, Some(Ended::Held));
    turn(&mut agent, 20 * S, None, &[serving]);
    assert!(agent.healthy(20 * S), "a start that serves ends it");
}

fn of_another(entry: VolumeEntry) -> [(&'static str, VolumeEntry); 3] {
    let (generation, epoch) = (
        ShardGeneration::new(3).unwrap(),
        ActivatedEpoch::new(2).unwrap(),
    );
    [
        (
            "another volume's",
            VolumeEntry {
                volume: VolumeId::new("vol-0f").unwrap(),
                ..entry
            },
        ),
        (
            "another shard's",
            VolumeEntry {
                shard: Shard::new(7).unwrap(),
                ..entry
            },
        ),
        (
            "another tenure's",
            VolumeEntry {
                tenure: Some((generation, epoch)),
                ..entry
            },
        ),
    ]
}

fn holds_under_a_suspend() -> [(&'static str, Status, Status); 3] {
    let starting = start(1, Phase::Starting, Some(Ended::Rerun));
    let serving = start(1, Phase::Serving, Some(Ended::Held));
    let ended = held_short(Some(Withdrawal::Suspend));
    let held = Status {
        phase: Phase::Held,
        ended: None,
        ..ended
    };
    let withdrawn = Status {
        phase: Phase::Withdrawn,
        entry: ended.entry.map(|entry| VolumeEntry {
            tenure: serving.tenure,
            ..entry
        }),
        ..serving
    };
    [
        ("the phase held", starting, held),
        ("an end held short of service", starting, ended),
        ("a tenure withdrawn behind a held start", serving, withdrawn),
    ]
}

#[test]
fn a_held_status_with_an_entry_of_another_that_names_a_suspend_counts_as_held() {
    let healthy = (true, Some(Health::Healthy));
    let unhealthy = (false, Some(Health::Unhealthy));
    let (mut read, mut wanted) = (Vec::new(), Vec::new());
    for (form, first, status) in holds_under_a_suspend() {
        let mut take = |whose: &'static str, entry: Option<VolumeEntry>, bit| {
            let mut agent = agent();
            sealed(&mut agent, 0, Some(&named()), &[first]);
            assert!(agent.healthy(0), "{form}: premise");
            let status = Status { entry, ..status };
            let (_, host) = sealed_with_host(&mut agent, 10 * S, None, &[status]);
            read.push((form, whose, (agent.healthy(10 * S), host.health)));
            wanted.push((form, whose, bit));
        };
        take("its own", status.entry, healthy);
        take("none", None, unhealthy);
        for (whose, entry) in of_another(status.entry.unwrap()) {
            take(whose, Some(entry), unhealthy);
        }
    }
    assert_eq!(read, wanted);
}

#[test]
fn a_held_status_with_an_entry_of_another_that_names_a_suspend_ends_the_heartbeat_s_kept_report() {
    let records = [record(1, OWN, Some(11)), record(2, OWN, Some(11))];
    let serving = start(1, Phase::Serving, Some(Ended::Rerun));
    let suspended = held_short(Some(Withdrawal::Suspend));
    let listed = |entry: Option<VolumeEntry>| {
        let mut agent = agent();
        let first = [serving, status(2, Phase::Serving)];
        turn(&mut agent, 0, Some(&records), &first);
        let held = Status { entry, ..suspended };
        let turns = [
            (10 * S, vec![status(2, Phase::Held), held]),
            (11 * S, vec![suspended]),
        ];
        turns.map(|(now, statuses)| {
            let inputs = Inputs {
                statuses: &statuses,
                clock: clock(now),
                ..Inputs::NONE
            };
            let (header, entries) = beat_to(&agent.turn(now, inputs), 11);
            assert!(!header.healthy, "premise: shard 2 holds");
            let tenure = |entry: &crate::failover::detect::beat::Entry| {
                (entry.shard, (entry.generation, entry.epoch))
            };
            entries.iter().map(tenure).collect::<Vec<_>>()
        })
    };
    let kept = vec![(serving.shard, serving.tenure.unwrap())];
    assert_eq!(
        listed(suspended.entry),
        [kept.clone(), kept],
        "its own entry"
    );
    assert_eq!(listed(None), [vec![], vec![]], "no entry");
    let read =
        of_another(suspended.entry.unwrap()).map(|(whose, entry)| (whose, listed(Some(entry))));
    let ended = |whose| (whose, [vec![], vec![]]);
    let wanted = ["another volume's", "another shard's", "another tenure's"].map(ended);
    assert_eq!(read, wanted);
}

#[test]
fn a_serving_status_ends_a_declared_hold_whatever_an_entry_of_another_says_of_a_suspend() {
    let serving = start(2, Phase::Serving, Some(Ended::Held));
    let entry = VolumeEntry {
        tenure: serving.tenure,
        ..held_short(Some(Withdrawal::Suspend)).entry.unwrap()
    };
    let read = of_another(entry).map(|(whose, entry)| {
        let mut agent = agent();
        let declared = start(2, Phase::Starting, Some(Ended::Held));
        turn(&mut agent, 0, Some(&named()), &[declared]);
        assert!(!agent.healthy(0), "premise: the start declares");
        let status = Status {
            entry: Some(entry),
            ..serving
        };
        turn(&mut agent, 10 * S, None, &[status]);
        (whose, agent.healthy(10 * S))
    });
    let healthy = |whose| (whose, true);
    let wanted = ["another volume's", "another shard's", "another tenure's"].map(healthy);
    assert_eq!(read, wanted);
}

const PERIOD: u64 = 10 * S;

#[derive(Debug, PartialEq)]
enum Seal {
    Early,
    Refused,
    Carried(Vec<VolumeEntry>),
}

fn reported(agent: &mut Agent, now: u64, statuses: &[Status], over: bool) -> Seal {
    let recovery_io = match over {
        true => Gauge::Known {
            used: 2,
            limit: std::num::NonZeroU64::MIN,
        },
        false => Gauge::Unavailable,
    };
    let inputs = Inputs {
        statuses,
        clock: clock(now),
        host: HostSample {
            recovery_io,
            ..HostSample::UNAVAILABLE
        },
        ..Inputs::NONE
    };
    let out = agent.turn(now, inputs);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    match (out.report, out.seal_refused) {
        (None, None) => Seal::Early,
        (None, Some(_)) => Seal::Refused,
        (Some(report), _) => {
            let mut reader = Reader::default();
            let read = reader.accept(&report, reader_key).unwrap();
            Seal::Carried(read.entries.clone())
        }
    }
}

fn first_start_reported() -> Agent {
    let mut agent = agent_reporting_each(PERIOD);
    let first = start(1, Phase::Starting, Some(Ended::Rerun));
    let read = sealed(&mut agent, 0, Some(&named()), &[first]);
    assert_eq!(read, (Vec::new(), MISSING), "premise: the first start");
    agent
}

fn held_at_4_s_with_the_next_start_at_5_s(last: Status) -> Agent {
    let mut agent = first_start_reported();
    let next = start(2, Phase::Starting, Some(Ended::Held));
    assert_eq!(reported(&mut agent, 4 * S, &[last], false), Seal::Early);
    assert_eq!(reported(&mut agent, 5 * S, &[next], false), Seal::Early);
    agent
}

#[test]
fn a_final_entry_of_a_start_held_short_of_service_is_carried_by_one_report_behind_the_next_start() {
    let finals = [
        (
            "a detected suspend",
            ended_short(1, Phase::Withdrawn, None, Some(Withdrawal::Suspend)),
        ),
        (
            "a first format held back",
            ended_short(1, Phase::Recovering, Some(Metadata::Unformatted), None),
        ),
        (
            "a root of an unsupported version",
            ended_short(1, Phase::Recovering, Some(Metadata::Unsupported), None),
        ),
    ];
    let next = start(2, Phase::Starting, Some(Ended::Held));
    let own = || Seal::Carried(vec![short(Phase::Starting, Ended::Held)]);
    for (name, last) in finals {
        let carried = || Seal::Carried(vec![last.entry.unwrap()]);
        let mut agent = held_at_4_s_with_the_next_start_at_5_s(last);
        assert_eq!(
            reported(&mut agent, 10 * S, &[], false),
            carried(),
            "{name}: the report 6 s behind the end and 5 s behind the next start's status"
        );
        assert_eq!(
            reported(&mut agent, 20 * S, &[], false),
            own(),
            "{name}: the next start's own entry in the report behind it"
        );
        assert_eq!(
            reported(&mut agent, 30 * S, &[], false),
            own(),
            "{name}: carried once"
        );

        let mut agent = first_start_reported();
        assert_eq!(reported(&mut agent, 9 * S, &[last], false), Seal::Early);
        assert_eq!(
            reported(&mut agent, 10 * S, &[], false),
            carried(),
            "{name}: the end's own row, 1 s old at the report"
        );
        assert_eq!(reported(&mut agent, 11 * S, &[next], false), Seal::Early);
        assert_eq!(
            reported(&mut agent, 20 * S, &[], false),
            own(),
            "{name}: carried once where its own row carried it"
        );
    }
}

#[test]
fn a_kept_final_entry_ends_at_a_sealed_report_at_a_later_tenure_and_one_grace_behind_its_receipt() {
    let last = ended_short(1, Phase::Withdrawn, None, Some(Withdrawal::Suspend));
    let carried = || Seal::Carried(vec![last.entry.unwrap()]);
    let own = || Seal::Carried(vec![short(Phase::Starting, Ended::Held)]);

    let mut agent = held_at_4_s_with_the_next_start_at_5_s(last);
    assert_eq!(reported(&mut agent, 10 * S, &[], true), Seal::Refused);
    assert_eq!(
        reported(&mut agent, 10 * S + 1, &[], false),
        carried(),
        "a refused seal carried nothing: the retry carries the entry"
    );
    assert_eq!(reported(&mut agent, 20 * S + 1, &[], false), own());

    let mut agent = first_start_reported();
    let serving = start(2, Phase::Serving, Some(Ended::Held));
    assert_eq!(reported(&mut agent, 4 * S, &[last], false), Seal::Early);
    assert_eq!(reported(&mut agent, 6 * S, &[serving], false), Seal::Early);
    assert_eq!(
        reported(&mut agent, 10 * S, &[], false),
        Seal::Carried(Vec::new()),
        "a later incarnation's status that names a tenure ends the keeping"
    );

    for (clean_at, read) in [(64 * S, carried()), (64 * S + 1, own())] {
        let mut agent = held_at_4_s_with_the_next_start_at_5_s(last);
        for refused_at in (10..=60).step_by(10) {
            let seal = reported(&mut agent, refused_at * S, &[], true);
            assert_eq!(seal, Seal::Refused, "at {refused_at} s");
        }
        assert_eq!(
            reported(&mut agent, clean_at, &[], false),
            read,
            "the first sealed report, {clean_at} us behind the start and one grace behind 4 s at 64 s"
        );
    }

    let mut agent = held_at_4_s_with_the_next_start_at_5_s(last);
    let second = ended_short(2, Phase::Recovering, Some(Metadata::Unformatted), None);
    let third = start(3, Phase::Starting, Some(Ended::Held));
    assert_eq!(reported(&mut agent, 6 * S, &[second], false), Seal::Early);
    assert_eq!(reported(&mut agent, 8 * S, &[third], false), Seal::Early);
    assert_eq!(
        reported(&mut agent, 10 * S, &[], false),
        Seal::Carried(vec![second.entry.unwrap()]),
        "a later start's final entry takes the place of an earlier one that no report carried"
    );
    assert_eq!(reported(&mut agent, 20 * S, &[], false), own());
}
