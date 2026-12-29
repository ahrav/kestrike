//! The two rows whose threshold rests on a text outside the catalog. `owner-report-stale` pages on a number that
//! its premise bounds from below by the serving windows the tree configures. `suffix-flush-lag` tickets on the
//! assumed threshold that the report contract's `omitted` list names.

use serde_json::Value;

use super::{catalog, row};
use crate::failover::bounds::{Bounds, BoundsError};
use crate::host::agent::STALE_US;

const STALE: &str = "owner-report-stale";
const LAG: &str = "suffix-flush-lag";

/// The serving windows the tree's configurations hold, in microseconds. The configuration reader's sample states
/// its own. The other two stand in modules this one cannot name, so each is a mirrored figure: the gated owner's
/// `WINDOW_US` of `storage/device/spdk/hardware_tests/gated/owner.rs` and the soak store's `TENANCY_WINDOW_US` of
/// `soak/store.rs`. This case reads no change of either; the word table of the route guides holds both lines
/// beside the guide's sentence on the window. The lab owner's cases write a configuration text of their own with
/// the same window, in another crate, which no check holds to the number. A fixture's window is no configuration.
fn configured_windows() -> [u64; 3] {
    let sample = (crate::host::config::tests::VALID.lines())
        .find_map(|line| line.strip_prefix("window_us="))
        .and_then(|us| us.parse().ok())
        .expect("the sample states its window");
    [sample, 10_000_000, 10_000_000]
}

/// Whether the number of `row` covers a serving window of `window_us`: it stands at or above twice the window plus
/// the status staleness bound.
fn covers(row: &Value, window_us: u64) -> bool {
    let number = row["condition"]["value"]
        .as_u64()
        .expect("the row's number");
    2 * window_us + STALE_US <= number
}

/// The page's number stands at or above the serving window plus the Report's period, its deadline, its clock error
/// and the status staleness bound, so a Report submitted behind a close and answered inside its deadline cannot
/// renew the window while the page fires. The bounds refuse a window at the sum of its period, deadline and clock
/// error, whichever of the first two is the larger, so twice the window plus the staleness bound suffices. The
/// shipped number covers the largest window a configuration of the tree holds, 2 x 10 s + 3 s = 23 s, and every
/// window up to 28.5 s, 2 x 28.5 s + 3 s = 60 s, and none above it. A planted row one microsecond below what the
/// largest configured window needs does not cover it.
#[test]
fn the_page_on_a_report_s_age_covers_twice_the_largest_configured_window_and_the_staleness_bound() {
    for (period, deadline, tau) in [(90_000, 100_000, 1_000), (100_000, 90_000, 1_000)] {
        let at_the_sum = Bounds::new(8, 1, period + deadline + tau, deadline, period, tau);
        assert!(
            matches!(at_the_sum, Err(BoundsError::WindowTooShort { .. })),
            "a window at period {period}, deadline {deadline} and clock error {tau} together: {at_the_sum:?}"
        );
    }
    let shipped = row(&catalog(), STALE);
    let largest = configured_windows().into_iter().max().expect("a window");
    assert_eq!(largest, 10_000_000, "the largest configured window");
    assert!(covers(&shipped, largest), "{shipped}");
    assert!(covers(&shipped, 28_500_000), "{shipped}");
    assert!(!covers(&shipped, 28_500_001), "{shipped}");
    let mut planted = shipped;
    planted["condition"]["value"] = (2 * largest + STALE_US - 1).into();
    assert!(!covers(&planted, largest), "{planted}");
}

/// The report contract's `omitted` list states that the report carries no stall limit of the suffix log, so an alarm
/// on `entries.suffix.flush_lag_us` uses an assumed threshold at ticket severity. `suffix-flush-lag` is that alarm:
/// the one row of the catalog that reads the field, on a number labelled assumed, at ticket severity.
#[test]
fn the_flush_lag_alarm_the_contract_s_omitted_list_names_is_the_one_row_on_the_field() {
    let contract = super::report_contract();
    let omitted = contract["omitted"].as_array().expect("the omitted list");
    let named: Vec<&str> = (omitted.iter().filter_map(Value::as_str))
        .filter(|line| line.contains("an alarm on entries.suffix.flush_lag_us"))
        .collect();
    let [line] = &named[..] else {
        panic!("one line of the omitted list names the alarm: {named:?}");
    };
    assert!(
        line.contains("uses an assumed threshold at ticket severity"),
        "{line}"
    );
    let catalog = catalog();
    let rows = catalog["rows"].as_array().expect("the catalog's rows");
    let readers: Vec<&Value> = (rows.iter())
        .filter(|row| row["signal"] == "entries.suffix.flush_lag_us")
        .collect();
    let [reader] = &readers[..] else {
        panic!("one row reads the field: {readers:?}");
    };
    let read = (
        reader["id"].as_str(),
        reader["condition"]["op"].as_str(),
        reader["basis"]["condition.value"].as_str(),
        reader["severity"].as_str(),
    );
    let stated = (Some(LAG), Some("above"), Some("assumed"), Some("ticket"));
    assert_eq!(read, stated);
}
