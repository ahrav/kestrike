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
            for block in &read {
                assert_eq!(
                    issues(first, *block),
                    3,
                    "{what}: block {block}: a block of a read that lied loads or takes its class on two equal reads behind the lie"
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
            assert_eq!(
                (first.applied, issues(first, base.unwritten)),
                (1, 3),
                "{what}: the second issue lied, and the read is issued a third time"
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
                (0, 0, 1, 0),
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

#[test]
fn damaged_blocks_ahead_of_a_last_block_misread_once_drop_the_checkpoint_as_a_right_read_of_it_does()
 {
    let plan = Plan {
        one: Some(One::Remove),
        ..Plan::of(3_000, 16)
    };
    for seed in SEEDS {
        let base = built(seed, plan);
        let removed = base.closed.expect("the building tenure's last removal");
        assert_eq!(base.later.len(), 3, "seed {seed}: blocks ahead of the last");
        for damaged in 1..=base.later.len() {
            let ahead = &base.later[base.later.len() - damaged..];
            let lies = [Bad::Lying, Bad::Other(base.slot[0])].map(Form::Once);
            for form in [Form::Rest(Rest::Zero), lies[0], lies[1]] {
                let what = format!("seed {seed}, {damaged} damaged blocks, {form:?}");
                let mut world = base.world.fork();
                for unit in ahead {
                    damage(&world.volume.1, *unit, Rest::Xor);
                }
                let (unit, applied) = match form {
                    Form::Rest(_) => (ahead[0], 0),
                    _ => (base.last, 1),
                };
                let incs = with_reads(1, || recover(&mut world, (unit, form), [2, 0]));
                let first = &incs[0];
                assert!(
                    first.held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                    "{what}"
                );
                assert_eq!(first.applied, applied, "{what}");
                let warm = first
                    .end()
                    .warm
                    .as_ref()
                    .expect("the refused load's report");
                let warm = &warm.warm;
                assert_eq!(
                    (warm.suffix_damage, warm.suffix_tails, warm.suffix_unread),
                    (1, 0, 0),
                    "{what}"
                );
                let served = tally(incs.last().unwrap().ran(), &base.world.held, &base.ever);
                assert!(!served.back.contains(&removed), "{what}: {served:?}");
                assert_eq!(served, cold(&base.world.held), "{what}");
            }
        }
    }
}

fn keep_beside(media: &Media, block: &[u8]) -> u64 {
    let mut media = media.borrow_mut();
    let units = media.len() / IO_UNIT;
    let at = |unit: usize| unit * IO_UNIT..(unit + 1) * IO_UNIT;
    let spare = (0..units).rev().find(|unit| {
        class_of(*unit as u64) == Class::Payload && media[at(*unit)].iter().all(|byte| *byte == 0)
    });
    let spare = spare.expect("a payload unit no tenure wrote");
    media[at(spare)].copy_from_slice(block);
    spare as u64
}

#[test]
fn a_replacement_s_block_that_opens_once_with_another_record_behind_a_failed_read_holds_and_the_next_start_serves_the_replacement()
 {
    let plan = |one: One| Plan {
        one: Some(one),
        ..Plan::of(3_000, 14)
    };
    let suffix = |base: &Base| {
        let record = shard_record(&base.world.volume.0);
        *record.ancestry.as_slice().last().expect("a suffix")
    };
    for seed in SEEDS {
        let what = format!("seed {seed}");
        let base = built(seed, plan(One::Replace));
        let sibling = built(seed, plan(One::Remove));
        assert_eq!(
            (sibling.last, sibling.closed, suffix(&sibling)),
            (base.last, base.closed, suffix(&base)),
            "{what}: both tenures close one suffix at one block, over one key"
        );
        let mut world = base.world.fork();
        let removal = sibling.world.volume.1.borrow();
        let from = usize::try_from(base.last * UNIT).unwrap();
        let removal = keep_beside(&world.volume.1, &removal[from..from + IO_UNIT]);
        let form = Form::Each(Bad::Lying, Bad::Other(removal));
        let incs = with_reads(1, || recover(&mut world, (base.last, form), [2, 0]));
        let first = &incs[0];
        if let Opened::Live(ran) = &first.opened {
            let served = tally(ran, &base.world.held, &base.ever);
            panic!(
                "{what}: the load installs the removal that one wrong read returned and loses the replacement of key {:?}: {served:?}",
                base.closed
            );
        }
        assert!(
            first.held_on("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
            "{what}: {:?} {}",
            first.end().outcome,
            first.end().fell
        );
        assert_eq!(
            (first.applied, issues(first, base.last)),
            (2, 3),
            "{what}: the third issue is right"
        );
        assert!(first.before.checkpoint.is_some(), "{what}");
        assert_eq!(first.after.checkpoint, first.before.checkpoint, "{what}");
        let warm = &first
            .end()
            .warm
            .as_ref()
            .expect("the held load's report")
            .warm;
        assert_eq!((warm.suffix_unread, warm.suffix_damage), (1, 0), "{what}");
        let fired = firing(&first.end().entries);
        assert!(fired.contains(&("load-refused", 1)), "{what}: {fired:?}");
        assert_eq!(incs.len(), 2, "{what}");
        assert_eq!(
            tally(incs[1].ran(), &base.world.held, &base.ever),
            whole(&base.world.held),
            "{what}: the next start serves the second publication"
        );
    }
}
