//! The schedule's cases: the rows it keeps of a tape are the tape's own, for the steady span alone.

use std::io::Write;

use super::{Entry, Line, Row, Schedule, Section, Unbuilt, line, open_rows, open_rows_within};
use crate::measure::bounds::COUNT_MAX;
use crate::measure::tape::{self, TapeError};
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::raw::tests::{self as fixture, taped, workload};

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
/// class with a key that is no number. A section's opening is read whole: one of a known name that is cut
/// short, lacks its rows or its brace, holds bytes behind its brace, or holds a rate outside the open section
/// or none inside it, is refused. A number with a zero ahead of another digit is no number of a tape, and a
/// single zero is one.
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
    assert_eq!(line("[0,\"get\",0,0,1]", open), row(Some(0), 0, 0));
    let named = "opens a section of another name than load, open and saturation";
    let membered = "opens a section with other members than its rows and the open section's rate";
    let refused: [(&str, Option<Section>, &str); 31] = [
        ("{\"section\":\"steady\",\"rows\":4}", None, named),
        ("{\"section\":\"load", None, membered),
        ("{\"section\":\"open\"}", load, membered),
        ("{\"section\":\"open\",\"rows\":8}", load, membered),
        ("{\"section\":\"load\",\"rows\":4", None, membered),
        ("{\"section\":\"load\",\"rows\":4}x", None, membered),
        ("{\"section\":\"load\",\"rows\":04}", None, membered),
        ("{\"section\":\"load\",\"rows\":\"4\"}", None, membered),
        (
            "{\"section\":\"saturation\",\"rows\":4,\"rate\":8}",
            open,
            membered,
        ),
        (
            "{\"section\":\"open\",\"rows\":8,\"rate\":08}",
            load,
            membered,
        ),
        (
            "[null,\"fill\",03,2,1]",
            load,
            "holds a key that is no number",
        ),
        (
            "[00,\"get\",0,2,1]",
            open,
            "holds an offset that is no number",
        ),
        (
            "[null,\"fill\",0,02,1]",
            load,
            "holds a class that is no number",
        ),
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
/// the steady span of six seconds is dropped, and a key of the population of 64 stands below it. The schedule
/// keeps the SHA-256 of the whole text, the header's line and the dropped row among it.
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
    assert_eq!(
        schedule.tape_sha256(),
        "ed760dcf65b0f9b482c80c9506ccd1fcafd0310ab3720a4627cc9735ac5e5d53"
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

/// The fixture workload with `rate` requests a second for a steady span of `steady_s` seconds.
fn paced(rate: u64, steady_s: u64) -> Workload {
    let text = fixture::paced(rate, steady_s);
    Workload::read(text.as_bytes()).expect("the workload reads")
}

/// The open part of a workload holds `requests_per_second * steady_s` rows, and a part holds at most 33,554,432:
/// a workload of exactly that count is taken and one of a row more is refused with a sentence. A schedule is
/// built where its workload's open rows are exactly the most a part may hold, with every one of them and with
/// its tape printed once, and is refused a row above that, ahead of its tape: the writer is not called, for the
/// fixture workload under a smaller cap and for the widest workload the reader admits, 86,400,000,000 open
/// rows. A seed that is none of the workload's is the tape's fault, whatever the workload's count, and stands
/// ahead of the writer as well.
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
    let fault: &dyn std::error::Error = &over;
    assert_eq!(fault.to_string(), over.to_string());
    assert!(matches!(open_rows_within(&workload(), 3000), Ok(3000)));
    let refused = open_rows_within(&workload(), 2999);
    assert!(matches!(refused, Err(Unbuilt::Rows(3000))));
    let unprinted = |_: &mut dyn Write| -> Result<(), TapeError> { panic!("the tape is printed") };
    let mut printed = 0;
    let most = Schedule::built(&workload(), 3, 3000, |mut out| {
        printed += 1;
        tape::write(&workload(), 3, &mut out)
    });
    let most = most.expect("a schedule of exactly the most rows is built");
    assert_eq!((most.open().len(), printed), (3000, 1));
    let refused = Schedule::built(&workload(), 3, 2999, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Rows(3000))));
    let refused = Schedule::built(&workload(), 4, 3000, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Tape(TapeError::Seed))));
    let widest = paced(1_000_000, 86_400);
    let refused = open_rows(&widest);
    assert!(matches!(refused, Err(Unbuilt::Rows(86_400_000_000))));
    let refused = Schedule::built(&widest, 3, COUNT_MAX, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Rows(86_400_000_000))));
    let refused = Schedule::built(&widest, 4, COUNT_MAX, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Tape(TapeError::Seed))));
    let seed = Schedule::of(&workload(), 4).unwrap_err();
    assert_eq!(seed.to_string(), "the seed is none of the workload's seeds");
}

/// The fixture workload with `population` objects, `rate` requests a second, a steady span of `steady_s`
/// seconds and a restart span of `restart_span_s`.
fn shaped(population: u64, rate: u64, (steady_s, restart_span_s): (u64, u64)) -> Workload {
    let text = fixture::paced(rate, steady_s)
        .replace(
            "\"population_objects\":64",
            &format!("\"population_objects\":{population}"),
        )
        .replace(
            "\"restart_span_s\":2",
            &format!("\"restart_span_s\":{restart_span_s}"),
        );
    Workload::read(text.as_bytes()).expect("the workload reads")
}

/// The tool builds a tape of at most 33,554,432 rows a section, the count of a part's rows. The tape's open
/// section runs for the longer of `steady_s` and `restart_span_s`: a workload whose restart span gives it
/// exactly that count is taken and one of a row more is refused with a sentence, though its steady rows are
/// few. The two other sections hold a row for each object of the population: a population of exactly that
/// count is taken and one of an object more is refused. The widest workload the reader admits, 86,400,000,000
/// rows by its restart span, is refused as well. Each refusal stands ahead of the tape: under a smaller cap
/// the fixture's tape is printed once where a section holds exactly the cap, and its schedule holds the digest
/// of that tape's text; the writer is not called
/// where the open section or the population holds a row more. The count of the open part's own rows is judged
/// first.
#[test]
fn a_workload_whose_tape_holds_more_rows_in_a_section_than_a_part_is_refused_ahead_of_its_tape() {
    assert!(matches!(
        open_rows(&shaped(64, 524_288, (1, 64))),
        Ok(524_288)
    ));
    let over = open_rows(&shaped(64, 133_683, (1, 251))).unwrap_err();
    assert!(matches!(over, Unbuilt::Open(33_554_433)));
    assert_eq!(
        over.to_string(),
        "the tape's open section holds 33554433 rows, requests_per_second times the longer of steady_s and \
         restart_span_s, and the tool builds a tape of at most 33554432 rows a section"
    );
    let widest = open_rows(&shaped(64, 1_000_000, (1, 86_400)));
    assert!(matches!(widest, Err(Unbuilt::Open(86_400_000_000))));
    assert!(matches!(
        open_rows(&shaped(33_554_432, 500, (6, 2))),
        Ok(3000)
    ));
    let over = open_rows(&shaped(33_554_433, 500, (6, 2))).unwrap_err();
    assert!(matches!(over, Unbuilt::Population(33_554_433)));
    assert_eq!(
        over.to_string(),
        "the tape's load and saturation sections hold 33554433 rows each, population_objects, and the tool \
         builds a tape of at most 33554432 rows a section"
    );
    let both = open_rows(&shaped(33_554_433, 133_683, (251, 1)));
    assert!(
        matches!(both, Err(Unbuilt::Rows(33_554_433))),
        "the open part's rows first"
    );
    let both = open_rows(&shaped(33_554_433, 133_683, (1, 251)));
    assert!(
        matches!(both, Err(Unbuilt::Open(33_554_433))),
        "the open section ahead of the population"
    );
    let unprinted = |_: &mut dyn Write| -> Result<(), TapeError> { panic!("the tape is printed") };
    // A restart span of six seconds over a steady span of two: 1,000 steady rows and 3,000 rows of the open
    // section.
    let restart = shaped(64, 500, (2, 6));
    let mut printed = 0;
    let most = Schedule::built(&restart, 3, 3000, |mut out| {
        printed += 1;
        tape::write(&restart, 3, &mut out)
    });
    let most = most.expect("a tape whose open section holds exactly the cap is built");
    assert_eq!((most.open().len(), printed), (1000, 1));
    assert_eq!(most.tape_sha256(), fixture::tape_sha256(&restart, 3));
    let refused = Schedule::built(&restart, 3, 2999, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Open(3000))));
    // A population of 3,001 objects over the fixture's 3,000 open rows.
    let peopled = shaped(3001, 500, (6, 2));
    let mut printed = 0;
    let most = Schedule::built(&peopled, 3, 3001, |mut out| {
        printed += 1;
        tape::write(&peopled, 3, &mut out)
    });
    let most = most.expect("a tape whose population holds exactly the cap is built");
    assert_eq!((most.open().len(), printed), (3000, 1));
    assert_eq!(most.tape_sha256(), fixture::tape_sha256(&peopled, 3));
    let refused = Schedule::built(&peopled, 3, 3000, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Population(3001))));
    let refused = Schedule::built(&peopled, 4, 3000, unprinted);
    assert!(matches!(refused, Err(Unbuilt::Tape(TapeError::Seed))));
}

/// A schedule holds the counts of rows its workload names, which the reader follows: the open part's count, and
/// a row or more in each cycle of a rate part. A tape that gives the fixture workload two open rows and one row
/// in each other section is held to those counts alone, and one that lacks its saturation section gives no row
/// of it.
#[test]
fn a_schedule_is_held_to_the_counts_of_rows_its_workload_names() {
    let tape = "{\"form\":1}
{\"section\":\"load\",\"rows\":1}
[null,\"fill\",0,2,1]
{\"section\":\"open\",\"rows\":2,\"rate\":1}
[0,\"get\",64,1,1]
[5999999,\"get\",63,0,1]
{\"section\":\"saturation\",\"rows\":1}
[null,\"get\",0,3,1]
";
    let printed = |tape: &str| {
        let printed = Schedule::printed(&workload(), 3, |out| Ok(out.write_all(tape.as_bytes())?));
        printed.expect("the tape is printed")
    };
    let schedule = printed(tape);
    assert_eq!(schedule.counted(2, 1), Ok(()));
    let other = |section: &str, held: u64, named: u64| {
        Err(format!(
            "gives the schedule {held} rows of its {section} section, and the workload names {named}"
        ))
    };
    assert_eq!(schedule.counted(3, 1), other("open", 2, 3));
    assert_eq!(schedule.counted(1, 1), other("open", 2, 1));
    assert_eq!(schedule.counted(2, 2), other("load", 1, 2));
    let cut = tape.lines().take(6).map(|line| format!("{line}\n"));
    let unsaturated = printed(&cut.collect::<String>());
    assert_eq!(unsaturated.counted(2, 1), other("saturation", 0, 1));
    let unloaded = printed(&tape.replacen("[null,\"fill\",0,2,1]\n", "", 1));
    assert_eq!(unloaded.counted(2, 1), other("load", 0, 1));
}

/// A tape that gives a schedule another count of rows than its workload names ends the schedule's building: the
/// fixture workload names 3,000 open rows, and the tape holds one.
#[test]
#[should_panic(
    expected = "the tape gives the schedule 1 rows of its open section, and the workload names 3000"
)]
fn a_tape_of_another_count_of_rows_ends_the_schedule_s_building() {
    let tape = "{\"form\":1}\n{\"section\":\"open\",\"rows\":1,\"rate\":1}\n[0,\"get\",64,1,1]\n";
    let _ = Schedule::built(&workload(), 3, 3000, |out| {
        Ok(out.write_all(tape.as_bytes())?)
    });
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

#[test]
fn a_workload_with_a_composition_is_refused_ahead_of_its_tape_by_its_member() {
    let fixture = include_str!(
        "../../../../kestrike/src/storage/device/spdk/hardware_tests/cell/fixtures/composed-workload.json"
    );
    let composed = Workload::read(fixture.as_bytes()).expect("the cell's composed fixture reads");
    assert!(composed.seeds().contains(&34));
    assert!(matches!(
        Schedule::of(&composed, 34),
        Err(Unbuilt::Composition)
    ));
    assert!(matches!(open_rows(&composed), Err(Unbuilt::Composition)));
    let seeds = "\"seeds\":[3,5]";
    assert_eq!(fixture::WORKLOAD.matches(seeds).count(), 1);
    let member = r#""composition":{"retired_units":531,"invalidate_share":0,"replace_share":0,"attach_budget_bytes":268435456}"#;
    let drawless = fixture::WORKLOAD.replace(seeds, &format!("{member},{seeds}"));
    let drawless =
        Workload::read(drawless.as_bytes()).expect("the member with two zero shares reads");
    assert!(matches!(
        Schedule::of(&drawless, 3),
        Err(Unbuilt::Composition)
    ));
    assert_eq!(
        Unbuilt::Composition.to_string(),
        "the workload holds a composition, and the tool builds the tape of a workload with none"
    );
    assert!(
        Schedule::of(&workload(), 3).is_ok(),
        "the workload with no member"
    );
}
