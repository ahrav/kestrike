//! The command against the program that writes a driver's file: a run of the measuring driver
//! on its stand-in client, read by `measure-pair lines`. The command's other cases read
//! fixture files written by hand in the form's text, which follow no edit of the driver. Here
//! the driver's own writer makes the file, so a change of the driver's header, phase lines,
//! rows or closing line that the reader does not take fails a case of this crate.

use std::fs;

use super::super::super::fixtures::Desk;
use crate::json::{self, Value};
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

    let desk = Desk::new();
    desk.put("workload.json", WORKLOAD);
    let record = desk.path("record.json");
    let ended = desk.file(&samples, &["--record", record.to_str().expect("UTF-8")]);
    assert_eq!(ended.code, 0, "{:?}", ended.err);
    for row in ["hit-throughput", "fill-throughput"] {
        let target = format!("\"io2.{row}\"");
        assert!(ended.out.contains(&target), "{row}: {:?}", ended.err);
    }
    let record = fs::read_to_string(&record).expect("the record stands");
    let Ok(Value::Object(record)) = json::parse(&record) else {
        panic!("{record} is no JSON object");
    };
    let held = |name: &str| record.get(name).map(json::line);
    let means = r#"{"load": 4.0, "saturation": 4.0}"#;
    assert_eq!(held("in_flight_mean").as_deref(), Some(means));
    assert_eq!(held("debug_assertions").as_deref(), Some("false"));
}
