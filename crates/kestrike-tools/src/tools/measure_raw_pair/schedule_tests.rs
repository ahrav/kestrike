//! The schedule's cases: the rows it keeps of a tape are the tape's own, for the steady span alone.

use std::io::Write;

use super::{
    ByLine, Entry, Line, Row, Schedule, Section, Unbuilt, line, open_rows, open_rows_within,
};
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

/// A line of a tape behind its header opens a section or is a row of the section it stands in, in the tape's
/// form: each line the tape writer prints is read, and a line of another form is refused with what it holds.
/// A row of four members whose key is no number is refused by its count, and no row gives the schedule its
/// class with a key that is no number.
#[test]
fn a_line_of_another_form_than_a_tape_s_is_refused_with_what_it_holds() {
    let row = |offset_us: Option<u64>, key: u64, class: u8| {
        Ok(Line::Row(Row {
            offset_us,
            key,
            class,
        }))
    };
    let (load, open, saturation) = (
        Some(Section::Load),
        Some(Section::Open),
        Some(Section::Saturation),
    );
    let opens = |section: Section| Ok(Line::Opens(section));
    assert_eq!(
        line("{\"section\":\"load\",\"rows\":4}", None),
        opens(Section::Load)
    );
    assert_eq!(
        line("{\"section\":\"open\",\"rows\":8,\"rate\":8}", load),
        opens(Section::Open)
    );
    assert_eq!(
        line("{\"section\":\"saturation\",\"rows\":4}", open),
        opens(Section::Saturation)
    );
    assert_eq!(line("[null,\"fill\",3,0,1]", load), row(None, 3, 0));
    assert_eq!(
        line("[125000,\"get\",4,255,1]", open),
        row(Some(125_000), 4, 255)
    );
    assert_eq!(line("[null,\"get\",0,2,1]", saturation), row(None, 0, 2));
    let named = "opens a section of another name than load, open and saturation";
    let refused: [(&str, Option<Section>, &str); 19] = [
        ("{\"section\":\"steady\",\"rows\":4}", None, named),
        (
            "[null,\"fill\",0,2,1]",
            None,
            "stands ahead of the tape's first section",
        ),
        ("{\"rows\":4}", load, "is no row of a tape"),
        ("[null,\"fill\",0,2,1", load, "is no row of a tape"),
        (
            "[null,\"fill\",x,2]",
            load,
            "holds fewer members than a row's five",
        ),
        (
            "[0,\"get\",0,2]",
            open,
            "holds fewer members than a row's five",
        ),
        (
            "[null,\"get\",0,2,1,1]",
            saturation,
            "holds more members than a row's five",
        ),
        (
            "[null,\"fill\",x,2,1]",
            load,
            "holds a key that is no number",
        ),
        ("[0,\"get\",,2,1]", open, "holds a key that is no number"),
        (
            "[null,\"get\",-1,2,1]",
            saturation,
            "holds a key that is no number",
        ),
        (
            "[null,\"get\",0,2,1]",
            open,
            "holds an offset that is no number",
        ),
        (
            "[+5,\"get\",0,2,1]",
            open,
            "holds an offset that is no number",
        ),
        (
            "[0,\"fill\",0,2,1]",
            load,
            "holds an offset outside the open section",
        ),
        (
            "[0,\"get\",0,2,1]",
            saturation,
            "holds an offset outside the open section",
        ),
        (
            "[null,\"get\",0,2,1]",
            load,
            "holds another operation than its section's \"fill\"",
        ),
        (
            "[0,\"fill\",0,2,1]",
            open,
            "holds another operation than its section's \"get\"",
        ),
        (
            "[null,\"fill\",0,two,1]",
            load,
            "holds a class that is no number",
        ),
        (
            "[null,\"fill\",0,256,1]",
            load,
            "holds the class 256, above 255",
        ),
        (
            "[null,\"fill\",0,2,2]",
            load,
            "holds another last member than 1",
        ),
    ];
    for (text, within, reason) in refused {
        assert_eq!(line(text, within), Err(reason.to_owned()), "{text}");
    }
}

/// A schedule is built from the tape as it is printed: the header is not read, a row of the open section behind
/// the steady span of six seconds is dropped, and a key of the population of 64 stands below it.
#[test]
fn a_schedule_is_built_from_the_lines_of_a_printed_tape() {
    let tape = "{\"form\":1}
{\"section\":\"load\",\"rows\":1}
[null,\"fill\",0,2,1]
{\"section\":\"open\",\"rows\":3,\"rate\":1}
[0,\"get\",64,1,1]
[5999999,\"get\",63,0,1]
[6000000,\"get\",0,3,1]
{\"section\":\"saturation\",\"rows\":1}
[null,\"get\",0,3,1]
";
    let printed = Schedule::printed(&workload(), 3, |out| Ok(out.write_all(tape.as_bytes())?));
    let schedule = printed.expect("the tape is printed");
    let open = [
        Entry {
            offset_us: 0,
            above: true,
            class: 1,
        },
        Entry {
            offset_us: 5_999_999,
            above: false,
            class: 0,
        },
    ];
    assert_eq!(
        (schedule.open(), schedule.load(), schedule.saturation()),
        (&open[..], &[2][..], &[3][..])
    );
}

/// A tape that holds a line of another form ends the schedule's building with what the line holds: a load row of
/// four members whose key is no number gives the schedule no class.
#[test]
#[should_panic(
    expected = "a line of the tape holds fewer members than a row's five: [null,\"fill\",x,2]"
)]
fn a_tape_with_a_line_of_another_form_ends_the_schedule_s_building() {
    let tape = "{\"form\":1}\n{\"section\":\"load\",\"rows\":1}\n[null,\"fill\",x,2]\n";
    let _ = Schedule::printed(&workload(), 3, |out| Ok(out.write_all(tape.as_bytes())?));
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
