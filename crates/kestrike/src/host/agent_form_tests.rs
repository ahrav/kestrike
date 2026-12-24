use super::tests::{agent, placement, record, status};
use super::{Agent, Inputs, RESTART_GRACE_US, STALE_US, Synced, forms};
use crate::failover::detect::tests::clock;
use crate::failover::report::Phase;
use crate::host::link::{Incarnation, Status};

const S: u64 = 1_000_000;
const OWN: u64 = super::tests::OWN;

fn took(agent: &mut Agent, now: u64, statuses: &[Status]) {
    let inputs = Inputs {
        statuses,
        clock: clock(now),
        ..Inputs::NONE
    };
    let out = agent.turn(now, inputs);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
}

fn owner_with_a_standby_elsewhere(first: Status) -> Agent {
    let mut agent = agent();
    let (records, placement) = ([record(1, OWN, Some(11))], placement());
    let sync = Synced {
        records: &records,
        placement: &placement,
    };
    let inputs = Inputs {
        statuses: &[first],
        sync: Some(sync),
        clock: clock(0),
        ..Inputs::NONE
    };
    let out = agent.turn(0, inputs);
    assert!(out.refused.is_empty(), "{:?}", out.refused);
    agent
}

fn start(number: u64, phase: Phase) -> Status {
    let first = status(1, Phase::Serving).incarnation.get();
    let incarnation = Incarnation::new(first + number).unwrap();
    Status {
        incarnation,
        ..status(1, phase)
    }
}

fn starts_every_ten_seconds(count: u64) -> Agent {
    let mut agent = owner_with_a_standby_elsewhere(status(1, Phase::Serving));
    for number in 1..=count {
        took(
            &mut agent,
            number * 10 * S,
            &[start(number, Phase::Starting)],
        );
    }
    agent
}

#[test]
fn form_a_counts_the_silence_from_the_last_status_of_another_phase_than_starting() {
    let grace = RESTART_GRACE_US;
    forms::set(false, 0, false);
    let main = starts_every_ten_seconds(5);
    assert!(main.healthy(50 * S + grace), "main: five starts renew");
    assert!(!main.healthy(50 * S + grace + 1));

    forms::set(true, 0, false);
    let mut agent = starts_every_ten_seconds(5);
    assert!(
        agent.healthy(grace),
        "form A: inside the grace of the served run"
    );
    assert!(
        !agent.healthy(grace + 1),
        "form A: no start renewed the clock"
    );
    took(&mut agent, grace + S, &[start(5, Phase::Recovering)]);
    assert!(
        agent.healthy(2 * grace + S),
        "a run that recovers renews it"
    );
    assert!(!agent.healthy(2 * grace + S + 1));

    let mut unreported = owner_with_a_standby_elsewhere(status(2, Phase::Serving));
    took(&mut unreported, 40 * S, &[start(1, Phase::Starting)]);
    assert!(
        unreported.healthy(grace),
        "form A: a first status of the role"
    );
    assert!(
        !unreported.healthy(grace + 1),
        "form A: the role's run of mentions is the clock of its first `Starting` status"
    );
    forms::set(false, 0, false);
}

#[test]
fn form_b_renews_the_silence_clock_for_its_count_of_starts_that_serve_nothing() {
    let grace = RESTART_GRACE_US;
    forms::set(false, 3, false);
    let agent = starts_every_ten_seconds(5);
    assert!(
        agent.healthy(30 * S + grace),
        "form B: the third start renewed"
    );
    assert!(
        !agent.healthy(30 * S + grace + 1),
        "form B: the fourth and the fifth start did not"
    );

    let mut served = starts_every_ten_seconds(3);
    took(&mut served, 35 * S, &[start(3, Phase::Serving)]);
    for number in 4..=6 {
        took(
            &mut served,
            number * 10 * S,
            &[start(number, Phase::Starting)],
        );
    }
    assert!(served.healthy(60 * S + grace), "a served run ends the row");
    assert!(!served.healthy(60 * S + grace + 1));

    forms::set(false, 8, false);
    let eight = starts_every_ten_seconds(9);
    assert!(
        eight.healthy(80 * S + grace),
        "form B at 8: the eighth start renewed"
    );
    assert!(!eight.healthy(80 * S + grace + 1), "the ninth did not");
    forms::set(false, 0, false);
}

#[test]
fn form_c_ends_a_parked_row_s_exemption_at_the_staleness_bound() {
    let grace = RESTART_GRACE_US;
    forms::set(false, 0, false);
    let main = owner_with_a_standby_elsewhere(status(1, Phase::Parked));
    assert!(main.healthy(100 * grace), "main: a parked row at any age");

    forms::set(false, 0, true);
    let gone = owner_with_a_standby_elsewhere(status(1, Phase::Parked));
    assert!(
        gone.healthy(STALE_US + 1),
        "form C: stale and inside the grace"
    );
    assert!(gone.healthy(grace));
    assert!(!gone.healthy(grace + 1), "form C: stale and silent");

    let mut runs = owner_with_a_standby_elsewhere(status(1, Phase::Parked));
    for second in 1..=200 {
        took(&mut runs, second * S, &[status(1, Phase::Parked)]);
        assert!(
            runs.healthy(second * S),
            "a park that publishes, at {second} s"
        );
    }
    let closing = owner_with_a_standby_elsewhere(status(1, Phase::Closing));
    assert!(
        closing.healthy(100 * grace),
        "form C leaves a closing row exempt"
    );
    forms::set(false, 0, false);
}

#[test]
fn the_exact_form_keeps_the_clock_past_the_count_until_a_serving_status_names_a_tenure() {
    let grace = RESTART_GRACE_US;
    forms::set(false, 3, false);
    let mut built = starts_every_ten_seconds(5);
    took(&mut built, 55 * S, &[start(5, Phase::Recovering)]);
    assert!(
        built.healthy(55 * S + grace),
        "form B as built: a recovering status past the count renews"
    );
    assert!(!built.healthy(55 * S + grace + 1));

    forms::set(false, 3, false);
    forms::set_exact(true);
    let mut exact = starts_every_ten_seconds(5);
    took(&mut exact, 55 * S, &[start(5, Phase::Recovering)]);
    let bare = Status {
        tenure: None,
        ..start(5, Phase::Serving)
    };
    took(&mut exact, 56 * S, &[bare]);
    assert!(
        exact.healthy(30 * S + grace),
        "exact: the third start's clock stands"
    );
    assert!(
        !exact.healthy(30 * S + grace + 1),
        "exact: neither a recovering status nor a serving one with no tenure renews past the count"
    );
    took(&mut exact, 95 * S, &[start(5, Phase::Serving)]);
    assert!(
        exact.healthy(95 * S + grace),
        "exact: a served tenure renews"
    );
    assert!(!exact.healthy(95 * S + grace + 1));
    took(&mut exact, 100 * S, &[start(6, Phase::Starting)]);
    assert!(
        exact.healthy(100 * S + grace),
        "exact: the count went back to zero at the served tenure"
    );
    forms::set(false, 0, false);
}
