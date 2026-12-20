//! The command against the program that writes a driver's file: a run of the measuring driver
//! on its stand-in client, read by `measure-pair lines`. The command's other cases read
//! fixture files written by hand in the form's text, which follow no edit of the driver. Here
//! the driver's own writer makes the file. The reader must consume the header, the phase lines,
//! the rows and the closing line from the driver's clean stand-in run.
//! The samples header identifies `stand_in` as the sole member. Every request row names owner 0.

use super::super::super::fixtures::{Desk, held, recorded, text};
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
/// assertions, and the command takes the file it wrote: exit 0, with both throughput lines.
/// `measure-pair` copies `members` from the samples header into every output line and the
/// `--record` file.
/// The stand-in admits every request and decides it at its next turn, so each closed loop holds
/// the workload's 4 requests in flight through its whole span, and the record states a mean of
/// 4 for both.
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
    let driven = drive(&mut StandIn::default(), &tape, false, &mut samples);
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
    let means = r#"{"load": 4.0, "saturation": 4.0}"#;
    assert_eq!(held(&record, &["in_flight_mean"]), means);
    assert_eq!(held(&record, &["debug_assertions"]), "false");
    let named = r#", "members": {"stand_in": 1}}"#;
    let printed: Vec<&str> = ended.out.lines().collect();
    assert!(!printed.is_empty(), "{:?}", ended.err);
    for line in printed {
        assert!(line.ends_with(named), "{line}");
    }
    assert_eq!(held(&record, &["members"]), r#"{"stand_in": 1}"#);
}
