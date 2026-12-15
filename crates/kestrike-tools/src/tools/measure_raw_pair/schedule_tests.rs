//! The schedule's cases: the rows it keeps of a tape are the tape's own, for the steady span alone.

use super::{Entry, Schedule};
use crate::measure::tape::TapeError;
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::raw::tests::{taped, workload};

/// The small workload of the plan's case with its open section twice as long as its steady span.
const SMALL: &str = r#"{"kind":"io2","inputs":[],"sizes":{"object_bytes":[8192,15743,241011,8076],"metadata_bytes":[48,48,48,0],"weights":[1,1,1,1],"large_object_bytes":241011,"volume_gib":1,"population_objects":4,"keys":"uniform"},"rates":{"concurrency":2,"requests_per_second":8,"miss_share":0.25,"raw_flush":false},"durations":{"steady_s":1,"saturation_s":1,"restart_span_s":2,"refill_cap_s":1},"seeds":[1,2]}"#;

/// The schedule of seed 1 holds the tape's rows as the tape prints them: the open section's first eight rows of
/// its sixteen, a key of the population of four below it and keys 4 and 5 above it, and each section's classes.
#[test]
fn the_schedule_holds_the_tape_s_rows_for_the_steady_span() {
    let small = Workload::read(SMALL.as_bytes()).unwrap();
    let schedule = Schedule::of(&small, 1).unwrap();
    let entry = |offset_us, above, class| Entry {
        offset_us,
        above,
        class,
    };
    let open = [
        entry(0, false, 1),
        entry(125_000, true, 3),
        entry(250_000, false, 1),
        entry(375_000, true, 0),
        entry(500_000, false, 0),
        entry(625_000, false, 0),
        entry(750_000, false, 2),
        entry(875_000, false, 1),
    ];
    assert_eq!(
        schedule.open, open,
        "rate 8 for a steady second, of the section's 16 rows"
    );
    assert_eq!(schedule.load, [2, 1, 1, 0]);
    assert_eq!(schedule.saturation, [2, 0, 1, 2]);
    assert!(matches!(Schedule::of(&small, 3), Err(TapeError::Seed)));
}

/// The schedule of the fixture workload agrees, for each of its seeds, with the rows the fixture's own reader
/// takes from the tape's text: 3,000 open rows at 500 a second, and 64 rows in each other section.
#[test]
fn the_schedule_of_the_fixture_workload_is_the_fixture_reader_s() {
    for seed in [3, 5] {
        let (schedule, taped) = (Schedule::of(&workload(), seed).unwrap(), taped(seed));
        let open: Vec<_> = schedule
            .open
            .iter()
            .map(|entry| (entry.offset_us, entry.above, usize::from(entry.class)))
            .collect();
        assert_eq!(open, taped.open, "seed {seed}");
        let classes = |section: &[u8]| section.iter().map(|class| usize::from(*class)).collect();
        let sections: (Vec<usize>, Vec<usize>) =
            (classes(&schedule.load), classes(&schedule.saturation));
        assert_eq!(sections, (taped.load, taped.saturation), "seed {seed}");
        assert_eq!(open.len(), 3000);
        assert!(
            open.iter()
                .enumerate()
                .all(|(at, row)| row.0 == at as u64 * 2000)
        );
    }
    let (first, other) = (taped(3), taped(5));
    assert_ne!(first.open, other.open, "each seed has its own tape");
}
