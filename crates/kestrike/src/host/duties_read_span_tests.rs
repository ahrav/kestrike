use super::*;
use crate::failover::records::UNIT_ENTRIES;
use crate::storage::volume_fixture::{MAINTENANCE_LEN, RECOVERY_ROOM};

const WIDE: u8 = 48;

const GROW: Plan = Plan {
    keys: WIDE,
    fill_to: 46,
    ..Plan::of(3_000, 150)
};

const READ: Plan = Plan {
    keys: WIDE,
    ..VERIFY
};

fn named_slot(record: &ShardRecord) -> Option<[u64; 3]> {
    let named = record.checkpoint.filter(|named| named.units == 3)?;
    let first = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units);
    Some([first, first + 1, first + 2])
}

fn wide(seed: u64) -> (World, Ever) {
    let mut world = World::seeded(seed);
    let mut ever = Ever::new();
    for _ in 0..8 {
        let built = world.incarnate(Identity::owner(), GROW, None);
        let ran = built.ran();
        assert_eq!(ran.exit, Exit::Stopped);
        ever.extend(ran.ever.iter().cloned());
        let (head, durable) = ran.log.expect("the building tenure's log");
        if named_slot(&built.after).is_some() && head == durable {
            return (world, ever);
        }
    }
    panic!("no building tenure of seed {seed} left a slot of two data units");
}

struct Roomy {
    world: World,
    ever: Ever,
    slot: [u64; 3],
}

fn roomy(seed: u64) -> Roomy {
    let (mut world, mut ever) = wide(seed);
    let held = world.held.clone();
    let prep = world.incarnate(Identity::owner(), READ, None);
    let ran = prep.ran();
    assert_eq!(
        tally(ran, &held, &ever),
        whole(&held),
        "the control serves the ledger"
    );
    assert!(
        held.len() as u64 > UNIT_ENTRIES,
        "the ledger passes one data unit's rows: {}",
        held.len()
    );
    ever.extend(ran.ever.iter().cloned());
    let slot = named_slot(&prep.after).expect("a slot of two data units");
    Roomy { world, ever, slot }
}

struct Lengths(u32, usize);

impl Drop for Lengths {
    fn drop(&mut self) {
        MAINTENANCE_LEN.set(self.0);
        RECOVERY_ROOM.set(self.1);
    }
}

pub(super) fn with_reads<R>(units: u32, run: impl FnOnce() -> R) -> R {
    let _before = Lengths(
        MAINTENANCE_LEN.replace(units * IO_UNIT as u32),
        RECOVERY_ROOM.replace(4 * units as usize),
    );
    run()
}

const READS: [u32; 3] = [1, 2, 4];

fn lie(unit: u64, bad: Bad) -> Option<ReadFault> {
    Some(ReadFault {
        unit,
        bad,
        second: None,
        times: 1,
        skip: 0,
    })
}

fn covered(hit: (u64, u64), units: &[u64]) -> Vec<u64> {
    let read = hit.0..hit.0 + hit.1;
    units
        .iter()
        .copied()
        .filter(|unit| read.contains(unit))
        .collect()
}

#[test]
fn one_misread_of_a_data_unit_of_a_two_unit_slot_keeps_every_object_with_a_row_on_it() {
    for seed in SEEDS {
        let base = roomy(seed);
        let held = base.world.held.clone();
        for (at, bad) in [1, 2]
            .into_iter()
            .flat_map(|at| [(at, Bad::Lying), (at, Bad::Other(base.slot[3 - at]))])
        {
            let unit = base.slot[at];
            let mut world = base.world.fork();
            let inc = world.incarnate(Identity::owner(), READ, lie(unit, bad));
            let ran = inc.ran();
            assert_eq!(
                (inc.applied, issues(&inc, unit)),
                (1, 2),
                "seed {seed} unit {at} {bad:?}"
            );
            let warm = ran.warm.as_ref().expect("the load's report").warm;
            assert_eq!(
                (warm.failed_units, warm.unread_units, warm.reread_units),
                (0, 0, 1),
                "seed {seed} unit {at} {bad:?}"
            );
            assert_eq!(
                warm.installed as usize,
                held.len(),
                "seed {seed} unit {at} {bad:?}"
            );
            assert_eq!(
                tally(ran, &held, &base.ever),
                whole(&held),
                "seed {seed} unit {at} {bad:?}"
            );
            assert_eq!(firing(&ran.entries), NONE, "seed {seed} unit {at} {bad:?}");
            assert_eq!(
                inc.after.checkpoint, inc.before.checkpoint,
                "seed {seed} unit {at} {bad:?}"
            );
        }
    }
}

#[test]
fn one_misread_of_a_slot_read_of_one_two_or_four_units_loads_every_object() {
    let base = roomy(1);
    let held = base.world.held.clone();
    for units in READS {
        let mut longest = 0;
        for (at, bad) in (0..3).flat_map(|at| [(at, Bad::Lying), (at, Bad::Other(journal_unit(0)))])
        {
            let unit = base.slot[at];
            let mut world = base.world.fork();
            let inc = with_reads(units, || {
                world.incarnate(Identity::owner(), READ, lie(unit, bad))
            });
            let what = format!("reads of {units} units, unit {at}, {bad:?}");
            let ran = inc.ran();
            let read = covered(inc.hit.expect("the read that lied"), &base.slot);
            longest = longest.max(read.len());
            assert!(read.contains(&unit), "{what}: {read:?}");
            assert_eq!(inc.applied, 1, "{what}");
            for unit in &base.slot {
                let twice = usize::from(read.contains(unit));
                assert_eq!(issues(&inc, *unit), 1 + twice, "{what}: unit {unit}");
            }
            let warm = ran.warm.as_ref().expect("the load's report").warm;
            assert_eq!(
                (
                    warm.failed_units,
                    warm.unread_units,
                    warm.reread_units as usize
                ),
                (0, 0, read.len()),
                "{what}"
            );
            assert_eq!(warm.installed as usize, held.len(), "{what}");
            assert_eq!(tally(ran, &held, &base.ever), whole(&held), "{what}");
            assert_eq!(firing(&ran.entries), NONE, "{what}");
            assert_eq!(inc.after.checkpoint, inc.before.checkpoint, "{what}");
        }
        assert_eq!(
            longest > 1,
            units > 1,
            "reads of {units} units: a read carries several units of the slot"
        );
    }
}

#[test]
fn one_misread_of_a_journal_read_of_one_two_or_four_blocks_costs_no_record() {
    let base = base(1);
    let held = &base.world.held;
    let blocks: Vec<u64> = (base.certified.iter().copied())
        .chain(base.later.iter().copied())
        .chain([base.last, base.unwritten])
        .collect();
    let mut over_the_tail = 0;
    for units in READS {
        let mut longest = 0;
        for (unit, bad) in (blocks.iter())
            .flat_map(|unit| [(*unit, Bad::Lying), (*unit, Bad::Other(base.slot[0]))])
        {
            let mut world = base.world.fork();
            let form = Form::Once(bad);
            let incs = with_reads(units, || recover(&mut world, (unit, form), [2, 0]));
            let what = format!("reads of {units} blocks, unit {unit}, {bad:?}");
            let first = &incs[0];
            let hit = first.hit.expect("the read that lied");
            let read = covered(hit, &blocks);
            longest = longest.max(read.len());
            assert!(read.contains(&unit), "{what}: {read:?}");
            assert_eq!(first.applied, 1, "{what}");
            let tail = !covered(hit, &[base.unwritten]).is_empty();
            let thrice = issues(first, read[0]) == 3;
            over_the_tail += usize::from(thrice);
            assert!(
                tail || !thrice,
                "{what}: a read of written blocks alone settles at its second issue"
            );
            assert!(
                !(thrice && matches!(bad, Bad::Lying)),
                "{what}: a lie that fails the magic check, as the first unwritten block does, is settled by the second issue"
            );
            for block in &read {
                assert_eq!(
                    issues(first, *block),
                    2 + usize::from(thrice),
                    "{what}: block {block}"
                );
            }
            assert_eq!(first.after.checkpoint, first.before.checkpoint, "{what}");
            assert!(
                !matches!(first.opened, Opened::Short(_)),
                "{what}: a read that lied once holds no incarnation"
            );
            assert_eq!(incs.len(), 1, "{what}");
            let warm = first.ran().warm.as_ref().expect("the tenure's report").warm;
            assert_eq!(
                (
                    warm.suffix_damage,
                    warm.suffix_unread,
                    warm.suffix_tails,
                    warm.reread_tails
                ),
                (0, 0, 1, 1),
                "{what}"
            );
            assert_eq!(firing(&first.ran().entries), NONE, "{what}");
            let ran = incs.last().unwrap().ran();
            assert_eq!(tally(ran, held, &base.ever), whole(held), "{what}");
        }
        assert_eq!(
            longest > 1,
            units > 1,
            "reads of {units} blocks: a read carries several blocks of the suffix"
        );
    }
    assert!(
        over_the_tail > 0,
        "a read that lied over the first unwritten block was issued a third time"
    );
}

#[test]
fn one_misread_of_the_second_issue_of_the_read_that_holds_the_log_s_end_costs_no_record() {
    let base = base(1);
    let held = &base.world.held;
    for units in READS {
        for bad in [Bad::Lying, Bad::Other(base.slot[0])] {
            let mut world = base.world.fork();
            let lied = (base.unwritten, Form::Second(bad));
            let incs = with_reads(units, || recover(&mut world, lied, [2, 0]));
            let what = format!("reads of {units} blocks, {bad:?}");
            let first = &incs[0];
            let asked = issues(first, base.unwritten);
            let alike = asked == 2;
            assert_eq!(first.applied, 1, "{what}");
            assert!(
                asked == 3 || (alike && matches!(bad, Bad::Lying)),
                "{what}: the second issue lied, and the read is issued a third time unless each of its blocks fails the magic check in both issues: {asked}"
            );
            assert_eq!(first.after.checkpoint, first.before.checkpoint, "{what}");
            assert!(
                !matches!(first.opened, Opened::Short(_)),
                "{what}: a read that lied once holds no incarnation"
            );
            assert_eq!(incs.len(), 1, "{what}");
            let warm = first.ran().warm.as_ref().expect("the tenure's report").warm;
            assert_eq!(
                (
                    warm.suffix_damage,
                    warm.suffix_unread,
                    warm.suffix_tails,
                    warm.reread_tails
                ),
                (0, 0, 1, u32::from(alike)),
                "{what}"
            );
            assert_eq!(firing(&first.ran().entries), NONE, "{what}");
            assert_eq!(tally(first.ran(), held, &base.ever), whole(held), "{what}");
        }
    }
}

#[test]
fn a_restart_with_no_fault_reads_each_unit_once_and_the_block_of_the_tail_twice() {
    let base = base(1);
    let mut reads = base.reads.clone();
    reads.sort_unstable();
    let twice: Vec<u64> = (reads.windows(2))
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect();
    assert_eq!(twice, [base.unwritten], "{reads:?}");
    assert_eq!(reads.len(), 18, "{reads:?}");
}
