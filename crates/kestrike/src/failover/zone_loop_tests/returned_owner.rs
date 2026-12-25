//! `ZoneLoop` can plan the owner's `End` if the standby's last takeover attempt is at most four failure-detector
//! windows old at the report seal, even if the nomination has ended.

use crate::failover::records::{Host, ShardRecord};
use crate::failover::zone_loop::actuate::{Outcome, Reason, Verdict};
use crate::failover::zone_loop::config::{ConfigRefusal, MISSED_RENEWALS, NOMINATION_WINDOWS};
use crate::failover::zone_loop::evidence::HostEvidence;
use crate::failover::zone_loop::plan::Step;
use crate::storage::store::Key;

use super::actuate::Cell;
use super::observe::S;
use super::takeover_fence::{
    FRESH_US, advanced_end, detach_calls, fenced_cell, nominated_tick, nomination, owner_step,
    plans_end, verdict_of,
};

const TICK: u64 = 10 * S;
const WINDOW: u64 = S;
const NOMINATION: u64 = 4 * WINDOW;

fn cell() -> (Cell, Host, Host) {
    let (cell, owner) = fenced_cell();
    let standby = cell.shard(1).standby.unwrap();
    let bounds = &cell.bounds;
    assert_eq!(bounds.config().tick_us, TICK);
    assert_eq!(bounds.config().detector_window_us, WINDOW);
    assert_eq!(bounds.nomination_us(), NOMINATION);
    (cell, owner, standby)
}

#[test]
fn an_owner_silent_for_one_witness_and_heard_in_the_next_window_takes_no_end_on_any_later_tick() {
    for first_us in [NOMINATION + 1, 5 * S, TICK] {
        let (mut cell, owner, standby) = cell();
        let seq = cell.volume(1).live(owner).unwrap();
        for at in 0..8 {
            let age_us = first_us + at * TICK;
            let (survey, outcomes) = nominated_tick(&mut cell, standby, Some(age_us));
            let row = format!("an attempt {age_us} us old at the seal");
            assert_eq!(verdict_of(&survey, owner), HostEvidence::Live, "{row}");
            assert_eq!(verdict_of(&survey, standby), HostEvidence::Live, "{row}");
            assert!(!plans_end(&survey, owner), "{row}: an End");
            assert!(!outcomes.iter().any(owner_step(owner)), "{row}");
        }
        assert_eq!(cell.volume(1).live(owner), Some(seq), "{first_us}");
        cell.clean();
    }
}

#[test]
fn an_end_held_back_on_its_nomination_s_tick_stays_back_once_the_owner_is_heard() {
    let (mut cell, owner, standby) = cell();
    let seq = cell.volume(1).live(owner).unwrap();
    cell.ends = false;
    let (survey, _) = nominated_tick(&mut cell, standby, Some(NOMINATION));
    assert!(plans_end(&survey, owner), "the nomination's own tick");
    cell.ends = true;
    for at in 1..8 {
        let age_us = NOMINATION + at * TICK;
        let (survey, outcomes) = nominated_tick(&mut cell, standby, Some(age_us));
        assert!(!plans_end(&survey, owner), "tick {at}");
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {at}");
    }
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

#[test]
fn an_owner_that_stays_silent_is_ended_on_the_nomination_s_tick_and_behind_a_late_report() {
    let missed = Some((2 + MISSED_RENEWALS) * WINDOW);
    for age_us in [FRESH_US, Some(2 * WINDOW), missed, Some(NOMINATION)] {
        for late in 0..=3 {
            let (mut cell, owner, standby) = cell();
            cell.lose(owner.get());
            let row = format!("sealed at {age_us:?}, {late} ticks late");
            cell.ends = late == 0;
            let (survey, mut outcomes) = nominated_tick(&mut cell, standby, age_us);
            assert!(plans_end(&survey, owner), "{row}: the first tick");
            cell.silent.push(standby.get());
            for tick in 1..=late {
                assert!(!outcomes.iter().any(advanced_end(owner)), "{row}");
                cell.ends = tick == late;
                let (survey, next) = cell.tick();
                let read = verdict_of(&survey, standby);
                assert_eq!(read, HostEvidence::Live, "{row}: tick {tick}");
                assert!(plans_end(&survey, owner), "{row}: tick {tick}");
                outcomes = next;
            }
            assert!(outcomes.iter().any(advanced_end(owner)), "{row}");
            assert!(cell.volume(1).ended(owner), "{row}");
            assert_eq!(detach_calls(&cell, owner), 0, "{row}");
            cell.clean();
        }
    }
}

#[test]
fn a_raise_between_the_plan_and_the_end_keeps_the_owner_and_no_later_tick_ends_him() {
    let (mut cell, owner, standby) = cell();
    let entry = nomination(&cell, FRESH_US);
    let nominate = |cell: &mut Cell| {
        cell.survey_of(|number| match number == standby.get() {
            true => vec![entry],
            false => Vec::new(),
        })
    };
    let survey = nominate(&mut cell);
    assert!(plans_end(&survey, owner), "the plan ahead of the raise");
    let mut client = super::actuate::owner(cell.store());
    let read = client.read::<ShardRecord>(Key::Shard(entry.shard)).unwrap();
    client.bump(&read).unwrap();
    let (raised, held) = (cell.shard(1), cell.volume(1));
    assert_eq!(raised.attempts, read.value().attempts + 1);
    let outcomes = cell.actuate(&survey);
    cell.after_actuate();
    let waits = |of: &Outcome| {
        let end = matches!(of.step, Step::End { host, .. } if host == owner);
        end && of.verdict == Verdict::Wait(Reason::Moved)
    };
    assert!(outcomes.iter().any(waits), "{outcomes:?}");
    for tick in 0..8 {
        let survey = nominate(&mut cell);
        assert!(!plans_end(&survey, owner), "tick {tick}");
        let outcomes = cell.actuate(&survey);
        cell.after_actuate();
        assert!(!outcomes.iter().any(owner_step(owner)), "tick {tick}");
    }
    assert_eq!((cell.shard(1), cell.volume(1)), (raised, held));
    cell.clean();
}

#[test]
fn attempts_past_the_nomination_window_on_each_report_send_no_end_and_alarm_fence_at_its_bound() {
    let (mut cell, owner, standby) = cell();
    let seq = cell.volume(1).live(owner).unwrap();
    let (from, fence_us) = (cell.now_us, cell.bounds.fence_us());
    let mut alarmed = None;
    while cell.now_us <= from + fence_us + TICK {
        let at = cell.now_us;
        let (survey, outcomes) = nominated_tick(&mut cell, standby, Some(NOMINATION + 1));
        assert!(!plans_end(&survey, owner), "at {at}");
        let overdue = |of: &Outcome| {
            let end = matches!(of.step, Step::End { host, .. } if host == owner);
            end && of.verdict == Verdict::Alarm(Reason::Fence)
        };
        if outcomes.iter().any(overdue) {
            alarmed.get_or_insert(at);
        }
    }
    assert_eq!(alarmed, Some(from + fence_us));
    assert_eq!(cell.volume(1).live(owner), Some(seq));
    cell.clean();
}

#[test]
fn the_nomination_window_follows_the_configured_detector_window_and_stays_below_the_silent_window()
{
    let bounds = |detector_window_us: u64| {
        let mut config = super::config::config_of(8);
        config.detector_window_us = detector_window_us;
        config.validate().map(|bounds| bounds.nomination_us())
    };
    assert_eq!(bounds(WINDOW), Ok(NOMINATION));
    assert_eq!(bounds(3 * S), Ok(12 * S));
    assert_eq!(bounds(15 * S - 1), Ok(60 * S - 4));
    for past in [15 * S, u64::MAX / NOMINATION_WINDOWS + 1, u64::MAX] {
        assert_eq!(bounds(past), Err(ConfigRefusal::DetectorWindow), "{past}");
    }
}
