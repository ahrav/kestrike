//! These tests exercise the provider-call deadline when the clock advances between reads in `zone_loop::actuate`.

use crate::failover::loss::{Phase, Receipt};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::replace::Replaced;

use super::actuate::Cell;
use super::replace::{issued_at, lost_zone, open_with, receipt};
use super::turns::{replace_of, sent, two_attaches_requesting};

/// Each actuation's clock repeats the entry reading on its second read and advances one tick on its third.
fn late_at_the_call(cell: &mut Cell) -> Outcome {
    let tick_us = cell.bounds.config().tick_us;
    for _ in 0..8 {
        let survey = cell.survey();
        cell.script = vec![Some(0), Some(tick_us)];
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
    let (mut cell, lost) = lost_zone();
    let layout = cell.bounds.config().replacement;
    let open = open_with(&mut cell, &lost, layout, true);
    let step = late_at_the_call(&mut cell);
    assert_eq!(
        (step.verdict, step.replaced),
        (Verdict::Wait(Reason::Overrun), None)
    );
    assert_eq!(cell.fixture.world.provider.calls, 0);
    let issued = Receipt {
        phase: Phase::Issued,
        ..open
    };
    assert_eq!(receipt(&cell, 1), Some(issued));
    let (_, outcomes) = cell.tick();
    let sent = replace_of(&outcomes, 1).and_then(|step| step.replaced);
    assert_eq!(sent, Some(Replaced::Created(Ok(()))));
    assert_eq!(cell.fixture.world.provider.calls, 1);
}

#[test]
fn a_settling_read_whose_clock_passes_the_tick_behind_its_store_reads_sends_no_request() {
    let (mut cell, lost) = lost_zone();
    let layout = cell.bounds.config().replacement;
    let issued = issued_at(&mut cell, &lost, layout, true);
    cell.fixture.world.provider.volume_units = Some(layout.units + 1);
    let step = late_at_the_call(&mut cell);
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
