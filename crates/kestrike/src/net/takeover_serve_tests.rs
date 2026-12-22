//! Warm takeovers whose destinations hold more pairs than one publication tick maps.
//!
//! A warm takeover restores the retained cut in bounded ticks: a test build installs at most 16 entries a lane in
//! one install tick and maps at most 16 pairs a destination in one publication tick. The readiness commit opens
//! the load, so it must wait until the publication stage has mapped every restored pair. A commit that follows
//! the first publication tick leaves the pairs past the first 16 of a destination resident and unmapped: the load
//! opens and every GET of those entries misses. The oracle's rule for that loss is "a retained entry outside
//! every damage set was never served after host loss".
//!
//! Every run below is `cycles::run` over `Config::discovery` with no FILL, no INVALIDATE and no damage, so each
//! tenure retains exactly the 44 captured objects and each recovery of the retained cut needs more than one
//! publication tick. Each cycle recovers the shard through the production restart or takeover, attaches the
//! retained volume warm, and reads every object the history knows in an opening sweep.
//!
//! `run` owns every fixture and returns a report of plain values, so the test asserts on the report alone, after
//! the tenures have ended.

use super::takeover_history_tests::cycles::tape::Mix;
use super::takeover_history_tests::cycles::{Config, Cycle, Report, run};
use crate::sim::cut::Class;

/// The pairs one publication tick of a test build maps for a destination.
const TICK: u32 = 16;

/// The seeds of the runs. Under seed 27 the first two cycles are host-loss takeovers.
const SEEDS: [u64; 3] = [27, 1, 5];

/// The cycles of each run.
const CYCLES: u32 = 6;

#[unit_fixture]
/// Whether `cycle` recovered from a host loss: every class but the owner's process death, which the same host
/// recovers by its own restart.
fn host_loss(cycle: &Cycle) -> bool {
    cycle.class != Class::ProcessDeath
}

#[unit_fixture]
/// The failures of `report` against the property, each as one line; empty when the run upholds it.
///
/// The run must compose `cycles` tenures, so every recovery reached `Live` and served. Retention must pass and
/// the oracle must name no rule. Every tenure's opening sweep must serve its whole eligible set, which is the
/// cut's `entries` in a run that holds no FILL, INVALIDATE or damage. The ledger's conservation judgment is
/// left out: it judges resident growth across boundaries and not what a sweep serves.
fn unserved(report: &Report, cycles: u32, entries: u32) -> Vec<String> {
    let mut lines = Vec::new();
    if report.cycles.len() != cycles as usize {
        lines.push(format!(
            "{} of {cycles} recoveries reached a serving tenure",
            report.cycles.len()
        ));
    }
    if !report.retention.passed() {
        lines.push(format!("retention did not pass: {}", report.summary()));
    }
    if report.oracle != [None, None] {
        lines.push(format!("the oracle names {:?}", report.oracle));
    }
    for (at, cycle) in report.cycles.iter().enumerate() {
        if cycle.eligible != entries || cycle.served != cycle.eligible {
            lines.push(format!(
                "cycle {at} ({:?}, {:?}) served {} of {} retained entries, the cut holds {entries}",
                cycle.recovery, cycle.class, cycle.served, cycle.eligible
            ));
        }
    }
    lines
}

/// A run with no FILL, no INVALIDATE and no damage retains exactly the cut's 44 entries. Every recovered
/// tenure's opening sweep serves all 44, so no entry past the first publication tick of its destination was left
/// unmapped when the load opened.
#[test]
fn every_tenure_serves_the_whole_cut_past_one_publication_tick() {
    for seed in SEEDS {
        let config = Config {
            damage: 0,
            mix: Mix {
                fill: 0,
                invalidate: 0,
            },
            ..Config::discovery(seed, CYCLES)
        };
        let entries = u32::from(config.objects);
        assert!(
            entries > 2 * TICK,
            "premise: the cut holds more than two publication ticks of one destination"
        );
        let report = run(&config);
        let lines = unserved(&report, CYCLES, entries);
        assert!(lines.is_empty(), "seed {seed}: {}", lines.join("; "));
        assert!(
            report.cycles.iter().any(host_loss),
            "premise: seed {seed} composes a host loss"
        );
    }
}
