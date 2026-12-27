//! [`text`] prints the plan of a workload: the figures the raw cases run by, one line each, a name and its values
//! separated by single spaces, in the order of [`NAMES`].

use std::fmt::Write;

use crate::measure::workload::Workload;

/// The names of the plan's lines, in the plan's order.
pub const NAMES: [&str; 8] = [
    "object_bytes",
    "metadata_bytes",
    "population_objects",
    "volume_gib",
    "concurrency",
    "steady_s",
    "saturation_s",
    "raw_flush",
];

/// The plan of `workload`, the workload's own figures: each class's object bytes and metadata bytes, the
/// population, the span in GiB, the depth of the rate parts, the seconds of the tape's open section the open
/// part holds, the seconds in which the turns begin that start a rate part's rows, and whether the workload
/// asks for a flush behind a write, which the raw volume case refuses.
pub fn text(workload: &Workload) -> String {
    let joined = |values: &[u64]| {
        let words: Vec<String> = values.iter().map(u64::to_string).collect();
        words.join(" ")
    };
    let values = [
        joined(workload.object_bytes()),
        joined(workload.metadata_bytes()),
        workload.population_objects().to_string(),
        workload.volume_gib().to_string(),
        workload.concurrency().to_string(),
        workload.steady_s().to_string(),
        workload.saturation_s().to_string(),
        workload.raw_flush().to_string(),
    ];
    let mut plan = String::new();
    for (name, value) in NAMES.iter().zip(values) {
        writeln!(plan, "{name} {value}").expect("a string takes every write");
    }
    plan
}

#[cfg(test)]
#[path = "plan_tests.rs"]
pub(crate) mod tests;
