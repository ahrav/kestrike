//! The plan's case: the text for a workload, byte for byte as the raw cases of the cache crate read it.

use super::{NAMES, text};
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
