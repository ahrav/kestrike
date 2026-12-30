//! `status-late` fires at the first evaluation more than two default tick periods after the zone's last status.

use serde_json::json;

use super::controls::Step;
use super::{catalog, controls, fired, firing_times, part, row, row_at, validate};
use crate::failover::zone_loop::config::TICK_US;
use crate::failover::zone_loop::evidence::LISTING_GAP_TICKS;

const LATE: &str = "status-late";
const ABSENT: &str = "status-absent";

fn spaced(statuses: u64, steps: u64, store: bool) -> Vec<Step> {
    let mut history = Vec::new();
    for tick in 1..=statuses {
        if tick > 1 {
            history.extend((1..steps).map(|_| Step::Tick));
        }
        let mut part = part(1, tick);
        part.flags.store = store;
        history.push(Step::Status(vec![part]));
    }
    history
}

#[test]
fn the_window_is_two_default_tick_periods_and_ends_ahead_of_the_absence_window() {
    let catalog = catalog();
    let window = |id: &str| row(&catalog, id)["window"]["us"].as_u64().unwrap();
    assert_eq!(window(LATE), LISTING_GAP_TICKS * TICK_US);
    assert!(window(LATE) < window(ABSENT));
}

#[test]
fn a_zone_at_a_tick_period_of_30_s_reads_late_on_each_status_until_the_window_is_twice_its_period()
{
    let shipped = row(&catalog(), LATE);
    let healthy = spaced(5, 3, true);
    let (on, at) = firing_times(&shipped, &healthy);
    assert_eq!(
        on,
        [at[3], at[6], at[9], at[12]],
        "each status but the first"
    );
    let mut raised = shipped;
    raised["window"]["us"] = json!(2 * 30_000_000_u64);
    assert_eq!(fired(&raised, &healthy), []);
}

#[test]
fn a_store_fault_neither_raises_nor_silences_the_row_and_a_guard_on_it_is_refused() {
    let shipped = row(&catalog(), LATE);
    for store in [true, false] {
        let on_time = fired(&shipped, &spaced(4, 2, store));
        assert_eq!(on_time, [], "two periods apart, store {store}");
        let overrun = fired(&shipped, &spaced(2, 3, store));
        assert_eq!(overrun.len(), 1, "three periods apart, store {store}");
    }
    let mut guarded = catalog();
    let at = row_at(&guarded, LATE);
    guarded["rows"][at]["guard"] = json!([{"field": "zones.flags.store", "in": [false]}]);
    let refusals = validate(&guarded, &controls::names());
    let reasons: Vec<(&str, &str)> = (refusals.iter())
        .map(|refusal| (refusal.row.as_str(), refusal.reason.as_str()))
        .collect();
    assert_eq!(reasons, [(LATE, "absent takes no filters")]);
}

#[test]
fn one_long_silence_reads_late_first_and_absent_behind_it() {
    let catalog = catalog();
    for store in [true, false] {
        let mut steps = spaced(2, 1, store);
        steps.extend((0..8).map(|_| Step::Tick));
        let (late, at) = firing_times(&row(&catalog, LATE), &steps);
        let (absent, _) = firing_times(&row(&catalog, ABSENT), &steps);
        assert_eq!(late, [at[4]], "the first instant past 20 s of silence");
        assert_eq!(absent, [at[8]], "the first instant past 60 s of silence");
    }
}

#[test]
fn neither_absence_row_fires_ahead_of_a_zone_s_first_accepted_status_and_its_window_starts_there() {
    let catalog = catalog();
    let mut steps: Vec<Step> = (0..8).map(|_| Step::Tick).collect();
    steps.push(Step::Status(vec![part(1, 1)]));
    steps.extend((0..8).map(|_| Step::Tick));
    let (late, at) = firing_times(&row(&catalog, LATE), &steps);
    let (absent, _) = firing_times(&row(&catalog, ABSENT), &steps);
    let longest = row(&catalog, ABSENT)["window"]["us"].as_u64().unwrap();
    assert!(
        at[7] - at[0] > longest,
        "the evaluations ahead of the first status span more than both windows"
    );
    assert_eq!(late, [at[11]], "30 s behind the first status, at[8]");
    assert_eq!(absent, [at[15]], "70 s behind the first status, at[8]");
}
