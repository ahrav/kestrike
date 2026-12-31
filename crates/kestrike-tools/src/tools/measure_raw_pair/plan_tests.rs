//! The plan's cases: the text for a workload, byte for byte as the raw cases of the cache crate read it, and the
//! two ceilings a workload is refused above.

use super::{NAMES, text, within_ceilings};
use crate::measure::workload::Workload;
use crate::tools::measure_raw_pair::raw::tests::workload;

/// The workload whose plan and tape the cache crate's raw cases pin in their own fixtures.
pub(crate) const SMALL: &str = r#"{
 "kind": "io2-served",
 "inputs": [],
 "sizes": {
  "object_bytes": [8192, 15743, 241011, 8076],
  "metadata_bytes": [48, 48, 48, 0],
  "weights": [1, 1, 1, 1],
  "large_object_bytes": 241011,
  "volume_gib": 1,
  "population_objects": 4,
  "keys": "uniform"
 },
 "rates": {"concurrency": 2, "requests_per_second": 8, "miss_share": 0.25, "raw_flush": false},
 "durations": {"steady_s": 1, "saturation_s": 1, "restart_span_s": 1, "refill_cap_s": 1},
 "seeds": [1, 2]
}
"#;

/// The plan holds one line for each name in the plan's order, the name and its values separated by single
/// spaces: the text the raw cases' fixtures hold for the small workload, and the fixture workload's own.
#[test]
fn the_plan_is_one_line_for_each_figure_in_the_plan_s_order() {
    let small = Workload::read(SMALL.as_bytes()).unwrap();
    let expected = "object_bytes 8192 15743 241011 8076
metadata_bytes 48 48 48 0
population_objects 4
volume_gib 1
concurrency 2
steady_s 1
saturation_s 1
raw_flush false
";
    assert_eq!(text(&small), expected);
    assert_eq!(
        small.sha256(),
        "af8cd29b68a598848d9e3ed496b0a72b5037732450f1092fc53af75c2bdaf7c8"
    );
    let plan = text(&workload());
    let lines: Vec<&str> = plan.lines().collect();
    assert_eq!(lines.len(), NAMES.len());
    for (line, name) in lines.iter().zip(NAMES) {
        assert!(line.starts_with(&format!("{name} ")), "{line}");
    }
    assert_eq!(
        lines[2..7],
        [
            "population_objects 64",
            "volume_gib 1",
            "concurrency 4",
            "steady_s 6",
            "saturation_s 1"
        ]
    );
    let flushed = SMALL.replace("\"raw_flush\": false", "\"raw_flush\": true");
    let flushed = Workload::read(flushed.as_bytes()).unwrap();
    assert!(text(&flushed).ends_with("raw_flush true\n"));
}

/// Each figure stands under its own name: a workload whose single figures all differ prints each under the name
/// the workload file gives it, so no two of them have changed places.
#[test]
fn each_figure_of_the_plan_stands_under_its_own_name() {
    let varied = SMALL
        .replace("\"population_objects\": 4", "\"population_objects\": 7")
        .replace("\"volume_gib\": 1", "\"volume_gib\": 3")
        .replace("\"concurrency\": 2", "\"concurrency\": 6")
        .replace("\"steady_s\": 1", "\"steady_s\": 9")
        .replace("\"saturation_s\": 1", "\"saturation_s\": 5")
        .replace("\"restart_span_s\": 1", "\"restart_span_s\": 8")
        .replace("\"refill_cap_s\": 1", "\"refill_cap_s\": 11");
    let varied = Workload::read(varied.as_bytes()).unwrap();
    let expected = "object_bytes 8192 15743 241011 8076
metadata_bytes 48 48 48 0
population_objects 7
volume_gib 3
concurrency 6
steady_s 9
saturation_s 5
raw_flush false
";
    assert_eq!(text(&varied), expected);
}

/// A span of 95 GiB is taken and one of 96 GiB is refused by its place in the workload file, its value and the
/// ceiling. The value rules of the kind `io2-served` state the ceiling under "The workload's figures", in the
/// item on `volume_gib` and `population_objects`: the span ends at 95 GiB from the volume's start at the most.
#[test]
fn a_span_of_95_gib_is_taken_and_one_of_96_gib_is_refused_by_its_member_and_value() {
    let spanned = |gib: u64| {
        let text = SMALL.replace("\"volume_gib\": 1", &format!("\"volume_gib\": {gib}"));
        let read = Workload::read(text.as_bytes()).expect("the workload reads");
        assert_eq!(read.volume_gib(), gib);
        within_ceilings(&read)
    };
    assert_eq!(spanned(95), Ok(()));
    let refusal = "sizes.volume_gib: 96 is above the ceiling of 95";
    assert_eq!(spanned(96), Err(refusal.to_owned()));
}

/// A rate of 13,900 requests a second is taken and one of 13,901 is refused by its place in the workload file,
/// its value and the ceiling. The value rules of the kind `io2-served` state the ceiling under "The workload's
/// figures", in the item on `requests_per_second`: the rate is 13,900 at the most.
#[test]
fn a_rate_of_13900_a_second_is_taken_and_one_of_13901_is_refused_by_its_member_and_value() {
    let paced = |rate: u64| {
        let stated = format!("\"requests_per_second\": {rate}");
        let text = SMALL.replace("\"requests_per_second\": 8", &stated);
        let read = Workload::read(text.as_bytes()).expect("the workload reads");
        assert_eq!(read.requests_per_second(), rate);
        within_ceilings(&read)
    };
    assert_eq!(paced(13_900), Ok(()));
    let refusal = "rates.requests_per_second: 13901 is above the ceiling of 13900";
    assert_eq!(paced(13_901), Err(refusal.to_owned()));
}
