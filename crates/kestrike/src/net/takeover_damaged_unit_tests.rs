//! Seeded warm cycles across one damaged checkpoint row unit.
//!
//! The verdicts these tests check: "progress is every recovery Live"; "the recovery's loss report counts
//! exactly the injected row units"; "retention is ... every captured entry and every FILL acknowledged before an
//! earlier boundary that no acknowledged INVALIDATE covers and no injected unit holds, served its exact bytes at
//! every recovered tenure, warm takeovers and same-host restarts alike on the surviving volume"; and the four
//! verdicts and the quiescent conservation judgment each pass.
//!
//! Each scenario run is `cycles::run` over `Config::discovery(seed, 6)`: six recoveries of one shard whose named
//! checkpoint holds 44 captured objects on two row units. The tape of each pinned seed flips one row unit of
//! that checkpoint at rest and leaves it damaged before the recovery `PINNED` names. From that recovery on, a
//! correct warm load installs the entries of the intact row unit, reports the flipped unit as its loss and goes
//! Live, so the loss is the flipped unit's entries and nothing else.
//!
//! The sibling of each scenario run is the same seed with `damage: 0`: the tape draws the same recoveries and
//! leaves no unit damaged. It passes the same verdicts with an empty loss report, and its tenure at the pinned
//! recovery serves more entries than the scenario's, which shows that the scenario's tenure lost the flipped
//! unit's entries and still served the rest.
//!
//! `run` drops its world before it returns the report, so every assertion runs with no fixture alive.

use super::takeover_history_tests::cycles::{Config, Report, Verdict, run};

/// The cycles of every run.
const CYCLES: u32 = 6;

/// The pinned seeds, each with the cycle whose recovery is the first after the tape left a row unit flipped:
/// seed 1 a same-host restart, seed 8 a designated host's takeover, seed 11 a same-host restart after four
/// undamaged recoveries. Later cycles of the three runs recover the same damaged checkpoint by named-standby
/// takeovers, a stale designation's takeover and further restarts.
const PINNED: [(u64, usize); 3] = [(1, 1), (8, 2), (11, 4)];

#[unit_fixture]
/// The run of `seed` with the discovery configuration's damage allowance, or with none.
fn cycles(seed: u64, damage: bool) -> Report {
    let discovery = Config::discovery(seed, CYCLES);
    run(&Config {
        damage: if damage { discovery.damage } else { 0 },
        ..discovery
    })
}

/// Asserts the four verdicts and the quiescent conservation judgment of `report`, then that all six recoveries
/// reached a serving tenure which served its whole eligible set.
fn judged(report: &Report, seed: u64) {
    let lines = || report.lines().join("\n");
    // Progress is first: "every recovery Live". A recovery whose warm load refuses the checkpoint ends the run,
    // which leaves the later verdicts without their samples.
    let verdicts = [
        ("progress", &report.progress),
        ("safety", &report.safety),
        ("containment", &report.containment),
        ("retention", &report.retention),
        ("quiescent conservation", &report.conservation.exact),
    ];
    for (name, verdict) in verdicts {
        assert_eq!(
            *verdict,
            Verdict::Pass,
            "seed {seed}: the {name} verdict did not pass\n{}",
            lines()
        );
    }
    assert_eq!(
        report.oracle,
        [None, None],
        "seed {seed}: the oracle failed a rule\n{}",
        lines()
    );
    assert_eq!(
        report.cycles.len(),
        CYCLES as usize,
        "seed {seed}: a recovery did not reach a serving tenure\n{}",
        lines()
    );
    for (at, cycle) in report.cycles.iter().enumerate() {
        assert!(
            cycle.eligible > 0 && cycle.served == cycle.eligible,
            "seed {seed} cycle {at}: the tenure served {} of {} retained entries no injected unit holds\n{}",
            cycle.served,
            cycle.eligible,
            lines()
        );
    }
}

#[unit_fixture]
/// The failed units each cycle's loss report counts.
fn loss(report: &Report) -> Vec<u32> {
    (report.cycles.iter())
        .map(|cycle| cycle.failed_units)
        .collect()
}

/// Under each pinned seed the tape leaves one row unit of the named checkpoint flipped. Every recovery goes
/// Live, the four verdicts and the quiescent conservation judgment pass, each loss report counts no unit before
/// the flip and exactly the flipped unit from it on, and every tenure serves each retained entry that no
/// injected unit holds. The tenure after the flip serves fewer entries than the undamaged sibling's, and more
/// than none: the loss is the flipped unit's.
#[test]
fn a_flipped_row_unit_is_the_whole_loss_of_every_later_recovery() {
    for (seed, flipped) in PINNED {
        let report = cycles(seed, true);
        // Premise: the tape left a unit damaged. The harness counts its own injections before any recovery.
        assert!(
            report.composed.damaged > 0,
            "premise, seed {seed}: the tape left no unit damaged\n{}",
            report.lines().join("\n")
        );
        judged(&report, seed);
        let expected: Vec<u32> = (0..CYCLES as usize)
            .map(|at| u32::from(at >= flipped))
            .collect();
        assert_eq!(
            loss(&report),
            expected,
            "seed {seed}: the loss reports differ from one flipped row unit from cycle {flipped} on"
        );
        let sibling = cycles(seed, false);
        assert_eq!(
            report.composed.recoveries, sibling.composed.recoveries,
            "premise, seed {seed}: the sibling draws the scenario's recoveries"
        );
        let (damaged, intact) = (&report.cycles[flipped], &sibling.cycles[flipped]);
        assert_eq!(
            (damaged.recovery, damaged.tenure),
            (intact.recovery, intact.tenure),
            "premise, seed {seed}: the sibling recovers cycle {flipped} as the scenario does"
        );
        assert!(
            damaged.eligible < intact.eligible,
            "premise, seed {seed}: the flipped unit held no retained entry ({} against {})",
            damaged.eligible,
            intact.eligible
        );
    }
}

/// The siblings: the same seeds with no damage allowance leave no unit damaged, pass the same verdicts and
/// report no failed unit at any recovery. The scenario's test checks that each draws the scenario's recoveries.
#[test]
fn the_same_cycles_without_a_flip_report_no_loss() {
    for (seed, _) in PINNED {
        let report = cycles(seed, false);
        assert_eq!(
            report.composed.damaged, 0,
            "premise, seed {seed}: the sibling's tape left a unit damaged"
        );
        judged(&report, seed);
        assert_eq!(
            loss(&report),
            vec![0; CYCLES as usize],
            "seed {seed}: a loss report counts a unit the run did not flip"
        );
    }
}
