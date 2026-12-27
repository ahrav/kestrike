use super::tests::{OWN, agent, directory, fired, placement, planted, record, status};
use super::{Agent, Inputs, RESTART_GRACE_US, STALE_US, Synced, UNSERVED_STARTS};
use crate::failover::detect::tests::clock;
use crate::failover::records::{ShardRecord, VolumeId};
use crate::failover::report::{Ended, Phase};
use crate::host::link::{Incarnation, Status, StatusCell};
use crate::host::supervise::{
    BACKOFF_CAP_US, BACKOFF_US, Core, Event, Output, PUBLISH_TRIES, Policy, Terms, Unpublished,
};
use crate::host::time_namespace::Source;

const S: u64 = 1_000_000;
const GRACE: u64 = 60 * S;
const _: () = assert!(RESTART_GRACE_US == GRACE && STALE_US == 3 * S);

fn turn(agent: &mut Agent, now: u64, records: Option<&[ShardRecord]>, statuses: &[Status]) {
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

/// Only the first eight consecutive unserved starts renew the silence clock on receipt.
#[test]
fn a_starting_status_renews_the_silence_clock_for_eight_starts_that_serve_nothing() {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[status(1, Phase::Serving)]);
    for number in 1..=10_u64 {
        let label = match number % 2 {
            0 => Ended::Refused,
            _ => Ended::Rerun,
        };
        let starting = start(number, Phase::Starting, Some(label));
        turn(&mut agent, number * 10 * S, None, &[starting]);
        let renewed = number.min(8) * 10 * S;
        assert!(
            agent.healthy(renewed + GRACE),
            "behind start {number} under {label:?}: true up to one grace behind {renewed}"
        );
        assert!(
            !agent.healthy(renewed + GRACE + 1),
            "behind start {number} under {label:?}: false past one grace behind {renewed}"
        );
    }
}

/// Only the first `Starting` status per incarnation counts toward the eight consecutive unserved starts that
/// renew the silence clock.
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
    for number in 2..=9_u64 {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, (50 + number * 10) * S, None, &[starting]);
    }
    assert!(
        agent.healthy(130 * S + GRACE),
        "start 8, at 130 s, is the eighth start and renews the clock"
    );
    assert!(
        !agent.healthy(130 * S + GRACE + 1),
        "start 9, at 140 s, is the ninth start"
    );
}

#[test]
fn eight_starts_that_each_follow_the_last_by_one_grace_read_healthy_for_eight_graces() {
    let mut agent = agent();
    let first = start(1, Phase::Starting, None);
    turn(&mut agent, 0, Some(&named()), &[first]);
    for number in 2..=9_u64 {
        let at = (number - 1) * GRACE;
        assert!(agent.healthy(at), "one grace behind start {}", number - 1);
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, at, None, &[starting]);
    }
    assert!(
        agent.healthy(8 * GRACE),
        "eight graces behind the first start's status"
    );
    assert!(
        !agent.healthy(8 * GRACE + 1),
        "start 9, at 480 s, is the ninth start"
    );
}

/// Past the eighth unserved start only a `Serving` status renews the silence clock, and it resets the count.
#[test]
fn past_the_eighth_start_only_a_serving_status_renews_the_clock_and_sets_the_count_back() {
    let mut agent = after_starts(9);
    let short_of_serving = [
        (92, Phase::Recovering),
        (94, Phase::Standby),
        (96, Phase::Withdrawn),
    ];
    for (at, phase) in short_of_serving {
        let status = start(9, phase, Some(Ended::Rerun));
        turn(&mut agent, at * S, None, &[status]);
        assert!(agent.healthy(80 * S + GRACE), "{phase:?} at {at} s");
        assert!(
            !agent.healthy(80 * S + GRACE + 1),
            "{phase:?} of the ninth start, at {at} s, renewed the clock"
        );
    }
    let serving = start(9, Phase::Serving, Some(Ended::Rerun));
    turn(&mut agent, 100 * S, None, &[serving]);
    assert!(agent.healthy(100 * S + GRACE), "Serving at 100 s");
    assert!(!agent.healthy(100 * S + GRACE + 1), "Serving at 100 s");
    for number in 10..=18_u64 {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, (number + 1) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(180 * S + GRACE),
        "start 17, at 180 s, is the eighth start behind the served tenure"
    );
    assert!(
        !agent.healthy(180 * S + GRACE + 1),
        "start 18, at 190 s, is the ninth"
    );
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

/// After the eighth unserved start at 80 s, fresh `Parked` receipts keep `agent.healthy` true. When the 300 s
/// receipt goes stale, the grace measured from 80 s has already expired.
#[test]
fn a_park_behind_a_spent_count_is_exempt_while_it_publishes_and_silent_once_its_row_is_stale() {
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
        "the silence counts from the eighth start's receipt at 80 s"
    );
}

#[test]
fn eight_starts_span_39_s_of_the_supervisor_s_backoff_and_95_s_at_starts_of_8_s() {
    assert_eq!(UNSERVED_STARTS, 8);
    let policy = working_policy();
    for (run_us, eighth_us) in [(0, 39 * S), (8 * S, 95 * S)] {
        let (mut core, mut keeper) = (
            Core::new(policy, None, &Source::INITIAL).unwrap(),
            Unpublished::new(),
        );
        let mut agent = agent();
        turn(&mut agent, 0, Some(&named()), &[]);
        let (mut starts, mut now) = (Vec::new(), S);
        for _ in 0..10 {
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
            turn(&mut agent, now, None, &[starting]);
            starts.push(now);
            let rerun = Some(Ended::Rerun);
            let Some(Output::Wake { at_us }) =
                keeper.end(&mut core, incarnation, now + run_us, rerun, None)
            else {
                panic!("the end of the running incarnation starts a backoff");
            };
            now = at_us;
        }
        assert_eq!(
            starts[7] - starts[0],
            eighth_us,
            "starts that run for {run_us} us"
        );
        let turns = starts[0] + eighth_us + GRACE;
        assert!(agent.healthy(turns), "starts that run for {run_us} us");
        assert!(!agent.healthy(turns + 1), "starts that run for {run_us} us");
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

/// A restarted agent counts starts from zero.
#[test]
fn an_agent_s_restart_adds_at_most_eight_starts_and_one_grace_188_s_at_starts_of_8_s_under_the_capped_backoff()
 {
    let (mut core, mut keeper) = (
        Core::new(working_policy(), None, &Source::INITIAL).unwrap(),
        Unpublished::new(),
    );
    let (mut old, mut new) = (agent(), agent());
    turn(&mut old, 0, Some(&named()), &[]);
    let (mut starts, mut now) = (Vec::new(), S);
    for number in 1..=18 {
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
            ..=9 => turn(&mut old, now, None, &[starting]),
            _ => turn(&mut new, now, None, &[starting]),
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
        [starts[7], starts[8], starts[9], starts[16]],
        [96 * S, 112 * S, 128 * S, 240 * S],
        "the eighth start, the new agent's first sync, and the first and the eighth start it takes"
    );
    assert!(old.healthy(96 * S + GRACE), "the agent that ran on");
    assert!(!old.healthy(96 * S + GRACE + 1), "the agent that ran on");
    assert!(
        new.healthy(240 * S + GRACE),
        "one grace behind the eighth start the new agent takes"
    );
    assert!(
        !new.healthy(240 * S + GRACE + 1),
        "188 s behind the new agent's first sync, at 112 s"
    );
}

#[test]
fn a_replay_a_returned_row_a_refused_sync_and_a_change_of_volume_or_attempt_leave_a_spent_count_spent()
 {
    let rerun = Some(Ended::Rerun);
    let mut agent = after_starts(9);
    let replays = [
        start(9, Phase::Starting, rerun),
        start(3, Phase::Starting, rerun),
        status(1, Phase::Serving),
    ];
    turn(&mut agent, 100 * S, None, &replays);
    assert!(agent.healthy(80 * S + GRACE), "behind three replays");
    assert!(!agent.healthy(80 * S + GRACE + 1), "a replay renewed");

    let unplaced = Inputs {
        sync: Some(Synced {
            records: &[record(1, 11, Some(14))],
            directory: &directory(1, &[]),
        }),
        clock: clock(110 * S),
        ..Inputs::NONE
    };
    let out = agent.turn(110 * S, unplaced);
    assert!(!out.refused.is_empty(), "the detector refuses the sync");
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
        !agent.healthy(80 * S + GRACE + 1),
        "a start behind a refused sync and a bumped attempt count renewed"
    );

    let other = VolumeId::new("vol-ee").unwrap();
    turn(&mut agent, 150 * S, Some(&named_on(other)), &[]);
    turn(&mut agent, 220 * S, Some(&named_on(other)), &[]);
    turn(&mut agent, 230 * S, Some(&named()), &[]);
    for (at, number) in [(235, 11), (245, 12)] {
        let starting = start(number, Phase::Starting, rerun);
        turn(&mut agent, at * S, None, &[starting]);
    }
    assert!(
        agent.healthy(230 * S + GRACE),
        "one grace behind the sync at 230 s that names the role again"
    );
    assert!(
        !agent.healthy(230 * S + GRACE + 1),
        "a start behind the dropped row renewed"
    );

    turn(&mut agent, 300 * S, Some(&named_on(other)), &[]);
    for (at, number) in [(305, 13), (315, 14)] {
        let starting = Status {
            volume: other,
            ..start(number, Phase::Starting, rerun)
        };
        turn(&mut agent, at * S, None, &[starting]);
    }
    assert!(
        agent.healthy(300 * S + GRACE),
        "one grace behind the sync at 300 s that names the other volume"
    );
    assert!(
        !agent.healthy(300 * S + GRACE + 1),
        "a start on the shard's other volume renewed"
    );
}

/// After eight standby waits end, the ninth wait's last status at 99 s anchors the full `GRACE` interval
/// across the ownership sync at 100 s.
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
    turn(&mut agent, 130 * S, None, &[start(9, Phase::Serving, None)]);
    assert!(agent.healthy(130 * S + GRACE), "the takeover serves");
}

#[test]
fn the_incarnation_that_stands_when_a_sync_first_names_this_host_owner_counts_once() {
    let mut agent = agent();
    turn(&mut agent, 0, Some(&[record(1, 12, Some(OWN))]), &[]);
    turn(&mut agent, 90 * S, None, &[start(9, Phase::Standby, None)]);
    turn(&mut agent, 100 * S, Some(&named()), &[]);
    turn(&mut agent, 105 * S, Some(&named()), &[]);
    for number in 10..=18_u64 {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, (number + 1) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(170 * S + GRACE),
        "start 16, at 170 s, is the eighth start: the standing one and seven behind it"
    );
    assert!(
        !agent.healthy(170 * S + GRACE + 1),
        "start 17, at 180 s, is the ninth"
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
        newer.healthy(80 * S + GRACE),
        "one grace behind the role's eighth start, at 80 s"
    );
    assert!(
        !newer.healthy(80 * S + GRACE + 1),
        "the role's start at 165 s took the clock of the other shard's status at 150 s"
    );

    let mut older = after_starts(9);
    let other = VolumeId::new("vol-ee").unwrap();
    turn(&mut older, 150 * S, Some(&named_on(other)), &[]);
    turn(&mut older, 220 * S, Some(&named_on(other)), &[]);
    turn(&mut older, 225 * S, None, &[foreign(10)]);
    turn(&mut older, 230 * S, Some(&named()), &[]);
    turn(
        &mut older,
        300 * S,
        None,
        &[start(11, Phase::Starting, rerun)],
    );
    assert!(
        older.healthy(230 * S + GRACE),
        "one grace behind the sync at 230 s that names the role again"
    );
    assert!(
        !older.healthy(230 * S + GRACE + 1),
        "the role's start at 300 s renewed the clock"
    );

    let mut standing = agent();
    turn(&mut standing, 0, Some(&[record(1, 12, Some(OWN))]), &[]);
    turn(&mut standing, 10 * S, None, &[foreign(1)]);
    turn(&mut standing, 20 * S, Some(&named()), &[]);
    for number in 2..=10_u64 {
        let starting = start(number, Phase::Starting, rerun);
        turn(&mut standing, (number + 1) * 10 * S, None, &[starting]);
    }
    assert!(
        standing.healthy(100 * S + GRACE),
        "start 9, at 100 s, is the role's eighth start"
    );
    assert!(
        !standing.healthy(100 * S + GRACE + 1),
        "start 10, at 110 s, is the ninth"
    );
}

#[test]
fn a_serving_status_of_a_volume_the_record_no_longer_names_active_leaves_a_spent_count_spent() {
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
    assert!(
        agent.healthy(100 * S + GRACE),
        "one grace behind the sync at 100 s that names the other volume"
    );
    assert!(
        !agent.healthy(100 * S + GRACE + 1),
        "a Serving status of the displaced volume set the count back"
    );

    turn(&mut agent, 130 * S, None, &[on_other(21, Phase::Serving)]);
    for number in 22..=30_u64 {
        let starting = on_other(number, Phase::Starting);
        turn(&mut agent, (number - 8) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(210 * S + GRACE),
        "start 29, at 210 s, is the eighth behind the active volume's Serving status"
    );
    assert!(
        !agent.healthy(210 * S + GRACE + 1),
        "start 30, at 220 s, is the ninth"
    );
}

#[test]
fn a_serving_status_that_names_no_tenure_leaves_the_start_count_as_it_stands() {
    let fault = Some(Ended::Fault);
    let mut agent = agent();
    turn(&mut agent, 0, Some(&named()), &[]);
    for number in 1..=9_u64 {
        let at = number * 10 * S;
        turn(
            &mut agent,
            at,
            None,
            &[start(number, Phase::Starting, fault)],
        );
        let untenured = Status {
            tenure: None,
            ..start(number, Phase::Serving, fault)
        };
        turn(&mut agent, at + 5 * S, None, &[untenured]);
    }
    assert!(
        agent.healthy(85 * S + GRACE),
        "the eighth start's last status, at 85 s, renews the clock"
    );
    assert!(
        !agent.healthy(85 * S + GRACE + 1),
        "a Serving status that names no tenure set the count back"
    );

    turn(&mut agent, 100 * S, None, &[start(9, Phase::Serving, None)]);
    for number in 10..=18_u64 {
        let starting = start(number, Phase::Starting, fault);
        turn(&mut agent, (number + 1) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(180 * S + GRACE),
        "start 17, at 180 s, is the eighth behind the Serving status that names a tenure"
    );
    assert!(
        !agent.healthy(180 * S + GRACE + 1),
        "start 18, at 190 s, is the ninth"
    );
}

#[test]
fn the_count_ends_when_a_sync_no_longer_names_this_host_owner_and_the_takeover_keeps_one_grace() {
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
    for number in 10..=17_u64 {
        let starting = start(number, Phase::Starting, Some(Ended::Rerun));
        turn(&mut agent, (number + 11) * 10 * S, None, &[starting]);
    }
    assert!(
        agent.healthy(270 * S + GRACE),
        "start 16, at 270 s, is the eighth: the standing one and seven behind it"
    );
    assert!(
        !agent.healthy(270 * S + GRACE + 1),
        "start 17, at 280 s, is the ninth"
    );
}

#[test]
fn a_start_on_a_replacement_volume_counts_at_a_number_at_or_below_the_old_volume_s_last() {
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
            first.healthy(100 * S + GRACE),
            "number {}: one grace behind the sync at 100 s",
            8 - back
        );
        assert!(
            !first.healthy(100 * S + GRACE + 1),
            "number {}: the shard's ninth start, at 110 s, renewed the clock",
            8 - back
        );

        let mut standing = after_starts(7);
        turn(&mut standing, 80 * S, None, &[on_other(7 - back)]);
        turn(&mut standing, 90 * S, Some(&named_on(other)), &[]);
        turn(&mut standing, 100 * S, None, &[on_other(20)]);
        assert!(
            standing.healthy(80 * S + GRACE),
            "number {}: one grace behind the standing start's status, at 80 s",
            7 - back
        );
        assert!(
            !standing.healthy(80 * S + GRACE + 1),
            "number {}: the sync at 90 s counted no start, so the ninth, at 100 s, renewed the clock",
            7 - back
        );
    }
}

#[test]
fn one_shard_s_count_and_its_reset_leave_another_shard_s_as_they_stand() {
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
        agent.healthy(80 * S + GRACE),
        "one grace behind shard 1's eighth start, at 80 s"
    );
    assert!(
        !agent.healthy(80 * S + GRACE + 1),
        "shard 2's Serving statuses set shard 1's count back"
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
        agent.healthy(80 * S + GRACE),
        "the eighth start's status, at 80 s, renews the clock"
    );
    assert!(
        !agent.healthy(80 * S + GRACE + 1),
        "the ninth start's status, at 90 s, counted as no start"
    );
}

#[test]
fn a_living_park_behind_a_spent_count_reads_unhealthy_for_the_last_0_7_s_of_a_3_7_s_gap() {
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
            "the grace behind the eighth start's receipt, at 80 s, ended at 140 s"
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
fn a_serving_status_replaced_in_the_cell_ahead_of_the_agent_s_take_leaves_the_count_spent() {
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
        assert!(agent.healthy(80 * S + GRACE), "taken: {take_serving}");
        assert_eq!(
            agent.healthy(80 * S + GRACE + 1),
            take_serving,
            "only a Serving status the agent took sets the count back"
        );
    }
}

const NINTH: &str = "a start past the eighth renewed the silence clock";
const STALE: &str = "a stale Parked or Closing row was exempt from silence";

fn ninth_start() -> Result<(), &'static str> {
    let nine = after_starts(9);
    match nine.healthy(80 * S + GRACE) && !nine.healthy(80 * S + GRACE + 1) {
        true => Ok(()),
        false => Err(NINTH),
    }
}

fn stale_row() -> Result<(), &'static str> {
    for phase in [Phase::Parked, Phase::Closing] {
        let mut gone = agent();
        turn(&mut gone, 0, Some(&named()), &[status(1, phase)]);
        if !gone.healthy(GRACE) || gone.healthy(GRACE + 1) {
            return Err(STALE);
        }
    }
    Ok(())
}

#[test]
fn the_silence_clock_stops_at_the_eighth_start_and_a_stale_parked_or_closing_row_is_silent() {
    assert_eq!((ninth_start(), stale_row()), (Ok(()), Ok(())));
}

#[test]
fn control_a_rule_that_renews_at_every_status_and_exempts_a_parked_or_closing_row_at_any_age_fails_both()
 {
    let read = planted("unbounded", || (ninth_start(), stale_row(), fired()));
    let ninth = Err("a start past the eighth renewed the silence clock");
    let stale = Err("a stale Parked or Closing row was exempt from silence");
    assert_eq!(read, (ninth, stale, true));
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
