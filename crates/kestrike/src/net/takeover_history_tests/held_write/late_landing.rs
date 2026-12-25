//! Histories of a held device write whose bytes land after the successor's fence.
//!
//! Owner C dies with one write outstanding, as in the parent's `Lost` arm. The test copies the bytes of that write
//! onto its device unit after the fresh host D took the shard over. END-foreign is the premise that D's preempt
//! ends such a write. A post-fence landing violates that premise. A history records the load and GETs of D and
//! of D's same-host restart.

use super::super::readmitted::{Tenured, firsts, loaded, read_sweep, restart_of, rule_of, told};
use super::*;

/// The landing time relative to D's takeover and D's warm load.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Point {
    /// The write stays lost, as in the parent's `Lost` arm.
    Never,
    /// The landing follows D's warm load and D's first sweep.
    Behind,
}

#[derive(Debug)]
struct Shown {
    unit: u32,
    lsn: Option<u64>,
    /// True when the landing changed the bytes of the picked unit.
    changed: bool,
    d: Tenured,
    /// The tenure of D's same-host restart, or that restart's refusal as text.
    again: Result<Tenured, String>,
    judged: Result<usize, String>,
}

fn land(world: &World, unit: u32, late: &[u8]) -> bool {
    let mut changed = false;
    for (at, bytes) in late.chunks(IO_UNIT).enumerate() {
        let unit = unit + at as u32;
        changed |= world.unit(unit) != bytes;
        world.land(unit, bytes);
    }
    changed
}

fn run(point: Point, pick: Pick) -> Shown {
    let mut world = World::new(4, false);
    let (taken, _) = world.takeover(c_host());
    let taken = taken.expect("premise: C's takeover");
    let owner = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: C loads warm");
        let ends = serving.owner.certified().unwrap_or_default();
        let opened = serving.open_certifying(&world.records, &ends);
        assert!(opened, "premise: C's suffix opens");
        for _ in 0..pick.rounds {
            serving.step();
        }
        let (unit, lsn) = journal(world, serving, Arm::Lost, pick);
        let held = serving.control.held();
        let [command] = held.as_slice() else {
            panic!("premise: C dies with one held write");
        };
        let late = serving.control.submitted(command.token);
        let late = late.expect("premise: the held write carries its bytes");
        (unit, lsn, late)
    };
    let (unit, lsn, late) = serve(&mut world, taken, Source::Named, owner);
    assert_eq!(
        late.len() % IO_UNIT,
        0,
        "premise: the held write covers whole units"
    );

    world.designate_fresh();
    let (taken, _) = world.takeover(d_host());
    let taken = taken.expect("premise: D's takeover");
    let successor = |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
        assert_eq!(outcome, MetadataOutcome::Open, "premise: D loads warm");
        let mut tenured = loaded(serving, outcome);
        let opened = serving.open_certifying(&world.records, &tenured.ends);
        assert!(opened, "premise: D's suffix opens");
        read_sweep(world, serving, &mut tenured);
        let behind = point == Point::Behind && land(world, unit, &late);
        read_sweep(world, serving, &mut tenured);
        serving.capture_pass();
        serving.run_until_quiet();
        (tenured, behind)
    };
    let (d, changed) = serve(&mut world, taken, Source::Named, successor);

    let again = match restart_of(&world, d_host()).0 {
        Ok(restarted) => {
            let restarted_tenure =
                |world: &mut World, serving: &mut Serving<'_>, outcome: MetadataOutcome| {
                    let mut tenured = loaded(serving, outcome);
                    if outcome == MetadataOutcome::Open {
                        read_sweep(world, serving, &mut tenured);
                    }
                    tenured
                };
            Ok(serve(
                &mut world,
                restarted,
                Source::Named,
                restarted_tenure,
            ))
        }
        Err(refused) => Err(format!("{refused:?}")),
    };
    let judged = rule_of(world.judged()).map(|accounts| accounts.len());
    Shown {
        unit,
        lsn,
        changed,
        d,
        again,
        judged,
    }
}

fn line(root: u64, point: Point, shown: &Shown) -> String {
    let again = match &shown.again {
        Ok(tenured) => told(tenured),
        Err(refused) => format!("refused {refused}"),
    };
    format!(
        "late-landing: root {root}: {point:?}: unit {} lsn {:?} changed {} | D: {} | restart: {again} | judged {:?}",
        shown.unit,
        shown.lsn,
        shown.changed,
        told(&shown.d),
        shown.judged
    )
}

fn lost_fills(root: u64) -> &'static [u8] {
    &FILLS[Pick::of(root, Kind::Journal).among(BLOCKS)..]
}

fn kept(root: u64) -> Vec<u8> {
    let below = Pick::of(root, Kind::Journal).among(BLOCKS);
    (1..=4).chain(FILLS[..below].iter().copied()).collect()
}

fn seen(root: u64, point: Point) -> (String, Shown) {
    let shown = run(point, Pick::of(root, Kind::Journal));
    let name = line(root, point, &shown);
    println!("{name}");
    assert_eq!(
        shown.changed,
        point != Point::Never,
        "premise: a landing changes the picked unit's bytes: {name}"
    );
    let restart = shown.again.iter().flat_map(|again| &again.sweeps);
    for sweep in shown.d.sweeps.iter().chain(restart) {
        assert!(
            sweep.inexact.is_empty(),
            "every hit returns its label's exact bytes: {name}"
        );
    }
    (name, shown)
}

fn restarted(name: &str, shown: &Shown) -> Tenured {
    match &shown.again {
        Ok(again) => again.clone(),
        Err(refused) => panic!("premise: D's restart reaches its tenure: {refused}: {name}"),
    }
}

/// The histories of root `root`. Where the held block never lands, D's restart installs the kept objects and
/// answers the block's fills missing. With the landing behind D's load and first sweep and without it, D serves the
/// kept objects and answers the block's fills missing on both sweeps, and behind the landing D's restart loads and
/// serves what it serves behind a lost block.
fn the_restart_applies_no_record_of_a_landed_block(root: u64) {
    let (lost, kept) = (lost_fills(root).to_vec(), firsts(&kept(root)));
    let (name, never) = seen(root, Point::Never);
    let again = restarted(&name, &never);
    assert_eq!(
        (
            &again.sweeps[0].hits,
            &again.sweeps[0].missed,
            &never.judged
        ),
        (&kept, &lost, &Ok(3)),
        "a block that never lands stays missing at D's restart: {name}"
    );
    assert_eq!(
        again.report.warm.installed,
        kept.len() as u64,
        "D's restart installs the kept objects: {name}"
    );
    let (name, behind) = seen(root, Point::Behind);
    for shown in [&never, &behind] {
        for sweep in &shown.d.sweeps[..2] {
            assert_eq!(
                (&sweep.hits, &sweep.missed),
                (&kept, &lost),
                "D serves the kept objects and answers the block's fills missing, before and after the \
                 landing: {name}"
            );
        }
    }
    let landed = restarted(&name, &behind);
    assert_eq!(
        (
            landed.outcome,
            &landed.sweeps,
            landed.report.warm.installed,
            &behind.judged
        ),
        (
            MetadataOutcome::Open,
            &again.sweeps,
            again.report.warm.installed,
            &Ok(3)
        ),
        "D's restart applies no record of the landed block and serves what it serves behind a lost block: \
         {name}"
    );
}

#[test]
fn a_journal_block_landed_after_the_successors_load_is_not_replayed_by_the_next_recovery() {
    for root in PINNED {
        the_restart_applies_no_record_of_a_landed_block(root);
    }
}

/// The histories of each pinned root, run once under the replay's planted `OpenTail`, which reads C's suffix over
/// its recorded range. The arm in which the block never lands and D's own sweeps behind the landing pass, and the
/// run fails at the assertion on D's restart: the restart installs the landed block's fills, and the history's
/// rule for an entry that no cut captured fails.
#[test]
fn control_with_the_closed_suffix_read_the_restart_replays_a_block_landed_after_the_successors_load()
 {
    for root in PINNED {
        let failed = failure_under(DeltaReplayPlant::OpenTail, || {
            the_restart_applies_no_record_of_a_landed_block(root);
        });
        let restored = "Err(\"a recovery restored an entry its cut never captured\"))\n right: ";
        assert!(
            failed.contains("D's restart applies no record of the landed block")
                && failed.contains(restored),
            "root {root}: under the replay's plant OpenTail the history fails at its assertion on D's restart \
             behind the landing, whose reading ends in the rule for a restored entry: {failed}"
        );
    }
}
