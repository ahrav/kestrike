//! These tests exercise the provider-call deadline when the clock advances between reads in `zone_loop::actuate`.

use crate::failover::loss::{Phase, Receipt};
use crate::failover::reconcile::StandbyGate;
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::replace::Replaced;

use super::actuate::{Cell, Stalled};
use super::observe::S;
use super::replace::{issued_at, lost_zone, open_with, receipt};
use super::turns::{replace_of, sent, two_attaches_requesting};

fn late_at_the_call(cell: &mut Cell, third: Option<u64>) -> Outcome {
    for _ in 0..8 {
        let survey = cell.survey();
        cell.script = vec![Some(0), third];
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        let step = replace_of(&outcomes, 1).unwrap();
        if step.verdict != Verdict::Wait(Reason::Unconfirmed) {
            return step;
        }
    }
    panic!("the Replace step reached no spend within 8 ticks");
}

#[test]
fn a_create_whose_clock_passes_the_tick_behind_its_issue_write_sends_no_request() {
    for third in [Some(10 * S), None] {
        let (mut cell, lost) = lost_zone();
        assert_eq!(cell.bounds.config().tick_us, 10 * S);
        let layout = cell.bounds.config().replacement;
        let open = open_with(&mut cell, &lost, layout, true);
        let step = late_at_the_call(&mut cell, third);
        assert_eq!(
            (step.verdict, step.replaced),
            (Verdict::Wait(Reason::Overrun), None),
            "{third:?}"
        );
        assert_eq!(cell.fixture.world.provider.calls, 0, "{third:?}");
        let issued = Receipt {
            phase: Phase::Issued,
            ..open
        };
        assert_eq!(receipt(&cell, 1), Some(issued), "{third:?}");
        let (_, outcomes) = cell.tick();
        let sent = replace_of(&outcomes, 1).and_then(|step| step.replaced);
        assert_eq!(sent, Some(Replaced::Created(Ok(()))), "{third:?}");
        assert_eq!(cell.fixture.world.provider.calls, 1, "{third:?}");
    }
}

#[test]
fn a_settling_read_whose_clock_passes_the_tick_behind_its_store_reads_sends_no_request() {
    let (mut cell, lost) = lost_zone();
    let layout = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, layout, true);
    cell.fixture.world.provider.volume_units = Some(layout.units + 1);
    let step = late_at_the_call(&mut cell, Some(10 * S));
    assert_eq!(
        (step.verdict, step.replaced),
        (Verdict::Wait(Reason::Overrun), None)
    );
    assert_eq!(cell.fixture.world.provider.reads, 0);
    assert_eq!(receipt(&cell, 1), Some(issued));
    let (_, outcomes) = cell.tick();
    let sent = replace_of(&outcomes, 1).and_then(|step| step.replaced);
    assert_eq!(sent, Some(Replaced::Settled(Ok(None))));
    assert_eq!(cell.fixture.world.provider.reads, 1);
}

#[test]
fn an_attach_request_follows_the_return_of_the_entry_s_last_request_by_the_settle_time() {
    let (mut cell, _, _) = two_attaches_requesting();
    let config = cell.bounds.config();
    assert_eq!(config.attach_settle_us, config.tick_us);
    cell.call_us = config.tick_us / 10;
    let mut ticks = Vec::new();
    for tick in 1..=8_u32 {
        let (_, outcomes) = cell.tick();
        if sent(&outcomes, 1) > 0 {
            ticks.push(tick);
        }
    }
    assert!(ticks.len() >= 3, "{ticks:?}");
    let spaced = ticks.windows(2).all(|pair| pair[1] - pair[0] >= 2);
    assert!(spaced, "{ticks:?}");
}

#[test]
fn an_attach_whose_clock_reads_below_the_entry_reading_sends_no_request() {
    let (mut cell, _, _) = two_attaches_requesting();
    let before = cell.attach_calls().len();
    let survey = cell.survey();
    let gate = StandbyGate::qualified();
    let clock = Stalled::new(cell.now_us + S, Some(cell.now_us));
    let world = &mut cell.fixture.world;
    let outcomes = cell.zone.actuate(&gate, &survey, clock, world).unwrap();
    assert_eq!(cell.attach_calls().len(), before, "{outcomes:?}");
    let late = Verdict::Wait(Reason::Overrun);
    let refused = outcomes.iter().filter(|step| step.verdict == late).count();
    assert!(refused >= 1, "{outcomes:?}");
}

#[test]
fn a_reading_that_steps_back_behind_a_late_reading_sends_no_request() {
    let (mut cell, _, _) = two_attaches_requesting();
    let before = cell.attach_calls().len();
    let survey = cell.survey();
    let tick_us = cell.bounds.config().tick_us;
    cell.script = vec![Some(tick_us), Some(tick_us - S)];
    let outcomes = cell.actuate(&survey);
    assert_eq!(cell.attach_calls().len(), before, "{outcomes:?}");
    let late = Verdict::Wait(Reason::Overrun);
    let refused = outcomes.iter().filter(|step| step.verdict == late).count();
    assert_eq!(refused, 2, "{outcomes:?}");
}

#[test]
fn an_attach_whose_return_reading_fails_or_steps_back_waits_a_settle_time_behind_the_next_survey() {
    for back in [None, Some(0)] {
        let (mut cell, _, _) = two_attaches_requesting();
        let config = cell.bounds.config().clone();
        assert_eq!(config.attach_settle_us, config.tick_us);
        let survey = cell.survey();
        cell.script = vec![Some(S), back, Some(S), back];
        let outcomes = cell.actuate(&survey);
        assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 2, "{back:?}");
        cell.after_actuate();
        cell.now_us += 2 * config.tick_us;
        let (_, outcomes) = cell.tick();
        assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 0, "{back:?}");
        let (_, outcomes) = cell.tick();
        assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 2, "{back:?}");
    }
}

#[test]
fn an_attach_request_s_settle_time_counts_from_the_reading_behind_its_return() {
    let (mut cell, _, _) = two_attaches_requesting();
    let config = cell.bounds.config().clone();
    assert_eq!(config.attach_settle_us, config.tick_us);
    let survey = cell.survey();
    cell.script = vec![Some(0), Some(S), Some(S), Some(2 * S)];
    let outcomes = cell.actuate(&survey);
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 2, "{outcomes:?}");
    cell.after_actuate();
    let (_, outcomes) = cell.tick();
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 0, "{outcomes:?}");
    let (_, outcomes) = cell.tick();
    assert_eq!(sent(&outcomes, 1) + sent(&outcomes, 2), 2, "{outcomes:?}");
}

#[test]
fn an_attach_whose_clock_steps_back_behind_an_accepted_reading_sends_no_request() {
    for returned in [Some(5 * S), None] {
        let (mut cell, _, _) = two_attaches_requesting();
        let before = cell.attach_calls().len();
        let survey = cell.survey();
        cell.script = vec![Some(5 * S), returned, Some(3 * S)];
        let outcomes = cell.actuate(&survey);
        let sent = cell.attach_calls().len() - before;
        assert_eq!(sent, 1, "{returned:?}: {outcomes:?}");
        let late = Verdict::Wait(Reason::Overrun);
        let refused = outcomes.iter().filter(|step| step.verdict == late).count();
        assert_eq!(refused, 1, "{returned:?}: {outcomes:?}");
    }
}

#[test]
fn a_create_the_clock_refuses_at_its_call_leaves_its_call_to_the_next_create() {
    let mut config = super::config::config_of(8);
    config.replacements_inflight_max = 3;
    let tick_us = config.tick_us;
    let bounds = config.validate().unwrap().with_calls(1);
    let mut cell = Cell::with(6, 3, true, bounds);
    cell.run_until(400, Cell::designated);
    for record in [cell.shard(1), cell.shard(2)] {
        super::turns::lose_volume(&mut cell, &record);
    }
    let late = Some(Verdict::Wait(Reason::Overrun));
    let mut refused = [None; 2];
    for _ in 0..8 {
        let survey = cell.survey();
        cell.script = vec![Some(0), Some(tick_us), Some(tick_us)];
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        refused = [1, 2].map(|number| replace_of(&outcomes, number).map(|step| step.verdict));
        if refused[0] != Some(Verdict::Wait(Reason::Unconfirmed)) {
            break;
        }
    }
    assert_eq!(refused, [late; 2]);
    assert_eq!(cell.fixture.world.provider.calls, 0);
    cell.tick();
    cell.tick();
    assert_eq!(cell.fixture.world.provider.calls, 2);
}
