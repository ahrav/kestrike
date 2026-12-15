//! The schedule's cases: the rows it keeps of a tape are the tape's own, for the steady span alone.

use std::io::Write;

use super::{ByLine, Entry, Schedule, Unbuilt, open_rows, open_rows_within};
use crate::measure::bounds::COUNT_MAX;
use crate::measure::tape::TapeError;
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::raw::tests::{WORKLOAD, taped, workload};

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
    assert_eq!(
        (schedule.open(), schedule.load(), schedule.saturation()),
        (&open[..], &[2, 1, 1, 0][..], &[2, 0, 1, 2][..])
    );
    assert_eq!(
        (schedule.workload_sha256(), schedule.seed()),
        (small.sha256(), 1),
        "the schedule names the workload and the seed of its tape"
    );
    assert!(matches!(
        Schedule::of(&small, 3),
        Err(Unbuilt::Tape(TapeError::Seed))
    ));
    let single = SMALL.replace("\"population_objects\":4", "\"population_objects\":1");
    let single = Schedule::of(&Workload::read(single.as_bytes()).unwrap(), 1).unwrap();
    assert_eq!(
        (single.load().len(), single.saturation().len()),
        (1, 1),
        "the smallest population gives each cycle one row"
    );
}

/// The writer a tape is printed into hands on each line once and whole: a line that arrives over three writes,
/// two lines and an empty one in a single write, and no bytes that no line feed has ended.
#[test]
fn the_tape_s_writer_hands_on_each_line_whole() {
    let mut lines: Vec<String> = Vec::new();
    {
        let mut sink = ByLine {
            line: Vec::new(),
            take: |line: &str| lines.push(line.to_owned()),
        };
        let writes: [&[u8]; 4] = [
            b"[0,\"ge",
            b"t\",2,",
            b"1,1]\n{\"section\":\"open\"}\n\n[1]\n",
            b"held",
        ];
        for bytes in writes {
            assert_eq!(sink.write(bytes).unwrap(), bytes.len());
        }
        sink.flush().unwrap();
    }
    assert_eq!(
        lines,
        ["[0,\"get\",2,1,1]", "{\"section\":\"open\"}", "", "[1]"]
    );
}

/// The fixture workload with `rate` requests a second for a steady span of `steady_s` seconds.
fn paced(rate: u64, steady_s: u64) -> Workload {
    let text = WORKLOAD
        .replace(
            "\"requests_per_second\":500",
            &format!("\"requests_per_second\":{rate}"),
        )
        .replace("\"steady_s\":6", &format!("\"steady_s\":{steady_s}"));
    Workload::read(text.as_bytes()).expect("the workload reads")
}

/// The open part of a workload holds `requests_per_second * steady_s` rows, and a part holds at most 33,554,432:
/// a workload of exactly that count is taken and one of a row more is refused with a sentence. A schedule is
/// built where its workload's open rows are exactly the most a part may hold, with every one of them, and is
/// refused a row above that, ahead of its tape: the tape of the widest workload the reader admits,
/// 86,400,000,000 open rows, is never built. A seed that is none of the workload's is the tape's fault,
/// whatever the workload's count.
#[test]
fn a_workload_whose_open_part_holds_more_rows_than_a_part_may_is_refused_ahead_of_its_tape() {
    assert_eq!(COUNT_MAX, 33_554_432);
    assert!(matches!(open_rows(&workload()), Ok(3000)));
    assert!(matches!(open_rows(&paced(524_288, 64)), Ok(33_554_432)));
    let over = open_rows(&paced(133_683, 251)).unwrap_err();
    assert!(matches!(over, Unbuilt::Rows(33_554_433)));
    assert_eq!(
        over.to_string(),
        "the open part holds 33554433 rows, requests_per_second times steady_s, and a part of a raw samples \
         file holds at most 33554432"
    );
    assert!(matches!(open_rows_within(&workload(), 3000), Ok(3000)));
    let refused = open_rows_within(&workload(), 2999);
    assert!(matches!(refused, Err(Unbuilt::Rows(3000))));
    let most = Schedule::of_within(&workload(), 3, 3000);
    let most = most.expect("a schedule of exactly the most rows is built");
    assert_eq!(most.open().len(), 3000);
    let refused = Schedule::of_within(&workload(), 3, 2999);
    assert!(matches!(refused, Err(Unbuilt::Rows(3000))));
    let widest = paced(1_000_000, 86_400);
    let refused = Schedule::of(&widest, 3);
    assert!(matches!(refused, Err(Unbuilt::Rows(86_400_000_000))));
    let refused = Schedule::of(&widest, 4);
    assert!(matches!(refused, Err(Unbuilt::Tape(TapeError::Seed))));
    let seed = Schedule::of(&workload(), 4).unwrap_err();
    assert_eq!(seed.to_string(), "the seed is none of the workload's seeds");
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
