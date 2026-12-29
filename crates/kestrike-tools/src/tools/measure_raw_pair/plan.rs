//! [`text`] prints the plan of a workload: the figures the raw cases run by, one line each, a name and its values
//! separated by single spaces, in the order of [`NAMES`]. [`within_ceilings`] refuses a workload above the span's
//! or the rate's ceiling, which the measuring cell and the hit gate's client set, for this tool, for
//! `measure-drive` and for `measure-pair`.

use std::fmt::Write;

use super::raw::SPAN_GIB_MAX;
use crate::measure::workload::Workload;

/// The most requests a second of a workload that a measured run executes: the hit gate's client plans
/// 4,194,304 GETs in a run at the most, which is 13,981 a second for 300 steady seconds, and the ceiling is
/// that rate rounded down to a hundred.
const REQUESTS_PER_SECOND_MAX: u64 = 13_900;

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

/// Refuses a workload that no measured run executes: a span that ends above [`SPAN_GIB_MAX`] GiB from the
/// volume's start, behind which the measuring cell keeps blocks of its own, and a rate above 13,900 requests a
/// second. The workload reader holds neither member to these ceilings, so this tool, `measure-drive` and
/// `measure-pair` each call this function directly behind their read of a workload file, whatever kind the
/// file names.
///
/// # Errors
///
/// A member above its ceiling, by its place in the workload file, with its value and the ceiling.
pub fn within_ceilings(workload: &Workload) -> Result<(), String> {
    let held = [
        ("sizes.volume_gib", workload.volume_gib(), SPAN_GIB_MAX),
        (
            "rates.requests_per_second",
            workload.requests_per_second(),
            REQUESTS_PER_SECOND_MAX,
        ),
    ];
    match held.into_iter().find(|(_, value, ceiling)| value > ceiling) {
        Some((member, value, ceiling)) => Err(format!(
            "{member}: {value} is above the ceiling of {ceiling}"
        )),
        None => Ok(()),
    }
}

#[cfg(test)]
#[path = "plan_tests.rs"]
pub(crate) mod tests;
