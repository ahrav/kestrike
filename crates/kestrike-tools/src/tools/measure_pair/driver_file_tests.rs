//! The command against the program that writes a driver's file: a run of the measuring driver
//! on its stand-in client, read by `measure-pair lines`. The command's other cases read
//! fixture files written by hand in the form's text, which follow no edit of the driver. Here
//! the driver's own writer makes the file, so a change of the driver's header, phase lines,
//! rows or closing line that the reader does not take fails a case of this crate, for the forms
//! a clean run on the stand-in writes: no member of the client, no patch set of a native
//! install, the owner 0 and no instant of an engine's admission on every row, each
//! request a hit, a miss or an acknowledged fill, and a closing line of a run that closed.

use super::super::super::fixtures::{Desk, held, number, recorded, rows, text};
use crate::measure::tape;
use crate::measure::workload::Workload;
use crate::tools::measure_drive::{Plan, StandIn, Tape, drive};

/// 30 requests a second for 2 seconds, a tenth of them misses, over 64 keys of four small
/// classes, with 4 requests in flight in a closed loop and one second of saturation.
const WORKLOAD: &str = r#"{
 "kind": "io2",
 "inputs": [],
 "sizes": {"object_bytes": [64, 123, 1883, 63], "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1], "large_object_bytes": 1883, "volume_gib": 1,
  "population_objects": 64, "keys": "uniform"},
 "rates": {"concurrency": 4, "requests_per_second": 30, "miss_share": 0.1, "raw_flush": false},
 "durations": {"steady_s": 2, "saturation_s": 1, "restart_span_s": 2, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The driver runs the workload's tape on its stand-in, stated as a build without debug
/// assertions that linked no native install, and the command takes the file it wrote: exit 0,
/// with both throughput lines, each line with the mark of a writer that linked no install as
/// the one member of its `members`.
/// The stand-in admits every request and decides it at its next turn, so each closed loop holds
/// the workload's 4 requests in flight through its whole span, and the record states a mean of
/// 4 for both.
///
/// The load runs at the workload's concurrency, and its rows say so where its stamps do not:
/// each turn's four fills end at the stamp at which the next four start, so the stamps admit
/// eight requests in flight and force four, and the greatest `in_flight` of the phase's rows is
/// the four the stand-in held. The steady phase's count in the record is the greatest
/// `in_flight` of its rows.
#[test]
fn a_file_the_measuring_driver_writes_on_its_stand_in_is_read_at_exit_0() {
    let workload = Workload::read(WORKLOAD.as_bytes()).expect("the workload reads");
    let mut taped = Vec::new();
    tape::write(&workload, 1, &mut taped).expect("the tape is written");
    let taped = String::from_utf8(taped).expect("the tape is UTF-8");
    let plan = Plan::new(
        "pair",
        workload.object_bytes(),
        workload.metadata_bytes(),
        workload.concurrency(),
        workload.steady_s(),
        workload.saturation_s(),
        workload.sha256(),
    );
    let plan = plan.expect("the plan holds the workload's values");
    let tape = Tape::read(&taped, plan).expect("the driver's reader takes the tape");
    let mut samples = Vec::new();
    let driven = drive(&mut StandIn::default(), &tape, false, None, &mut samples);
    assert!(driven.is_ok(), "the run closes: {driven:?}");
    let samples = String::from_utf8(samples).expect("the samples file is UTF-8");
    // The command is given the driver's own bytes: each line ends in one line feed and no
    // other byte, so the lines written again are the file.
    let lines: Vec<String> = samples.lines().map(str::to_owned).collect();
    assert_eq!(text(&lines), samples, "the driver's bytes");

    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let (ended, record) = recorded(&desk, &lines, "record.json");
    for row in ["hit-throughput", "fill-throughput"] {
        let target = format!("\"io2.{row}\"");
        assert!(ended.out.contains(&target), "{row}: {:?}", ended.err);
    }
    let mark = ", \"members\": {\"no_install\": 1}}";
    assert!(
        ended.out.lines().all(|line| line.ends_with(mark)),
        "{}",
        ended.out
    );
    let means = r#"{"load": 4.0, "saturation": 4.0}"#;
    assert_eq!(held(&record, &["in_flight_mean"]), means);
    assert_eq!(held(&record, &["debug_assertions"]), "false");
    let stated = |phase: &str| {
        let stated = lines[rows(&lines, phase)].iter().map(|row| number(row, 11));
        stated.max().expect("the phase holds a row")
    };
    assert_eq!(stated("load"), workload.concurrency());
    assert_eq!(held(&record, &["in_flight", "load"]), "4");
    assert_eq!(held(&record, &["in_flight_most", "load"]), "8");
    let steady = stated("steady").to_string();
    assert_eq!(held(&record, &["in_flight", "steady"]), steady);
}
