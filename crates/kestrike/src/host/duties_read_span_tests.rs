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

fn wide(seed: u64, grow: Plan) -> (World, Ever) {
    let mut world = World::seeded(seed);
    let mut ever = Ever::new();
    for _ in 0..8 {
        let built = world.incarnate(Identity::owner(), grow, None);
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
    roomy_by(seed, GROW)
}

fn roomy_by(seed: u64, grow: Plan) -> Roomy {
    let (mut world, mut ever) = wide(seed, grow);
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

pub(in crate::host::duties) fn with_reads<R>(units: u32, run: impl FnOnce() -> R) -> R {
    let _before = Lengths(
        MAINTENANCE_LEN.replace(units * IO_UNIT as u32),
        RECOVERY_ROOM.replace(4 * units as usize),
    );
    run()
}

const READS: [u32; 3] = [1, 2, 4];

fn covered(hit: (u64, u64), units: &[u64]) -> Vec<u64> {
    let read = hit.0..hit.0 + hit.1;
    units
        .iter()
        .copied()
        .filter(|unit| read.contains(unit))
        .collect()
}

#[test]
fn one_misread_of_a_data_unit_of_a_two_unit_slot_holds_the_start_and_costs_no_object_with_a_row_on_it()
 {
    for seed in SEEDS {
        let base = roomy(seed);
        let held = base.world.held.clone();
        for (at, bad) in [1, 2]
            .into_iter()
            .flat_map(|at| [(at, Bad::Lying), (at, Bad::Other(base.slot[3 - at]))])
        {
            let what = format!("seed {seed} unit {at} {bad:?}");
            let unit = base.slot[at];
            let mut world = base.world.fork();
            let first = world.incarnate(Identity::owner(), READ, Form::Once(bad).fault(unit, true));
            held_and_nothing_written(&first, &what);
            assert_eq!((first.applied, issues(&first, unit)), (1, 2), "{what}");
            let warm = refusal_of(&first).warm;
            assert_eq!(
                (warm.failed_units, warm.unread_units, warm.disputed_units),
                (0, 1, 1),
                "{what}"
            );
            let next = world.incarnate(Identity::owner(), READ, None);
            let ran = next.ran();
            let warm = ran.warm.as_ref().expect("the load's report").warm;
            assert_eq!(warm.installed as usize, held.len(), "{what}");
            assert_eq!(tally(ran, &held, &base.ever), whole(&held), "{what}");
            assert_eq!(firing(&ran.entries), NONE, "{what}");
        }
    }
}

#[test]
fn one_misread_of_a_slot_read_of_one_two_or_four_units_leaves_each_changed_unit_unread() {
    let base = roomy(1);
    let held = base.world.held.clone();
    for units in READS {
        let mut longest = 0;
        for (at, bad) in (0..3).flat_map(|at| [(at, Bad::Lying), (at, Bad::Other(journal_unit(0)))])
        {
            let unit = base.slot[at];
            let mut world = base.world.fork();
            let (first, next) = with_reads(units, || {
                let first =
                    world.incarnate(Identity::owner(), READ, Form::Once(bad).fault(unit, true));
                (first, world.incarnate(Identity::owner(), READ, None))
            });
            let what = format!("reads of {units} units, unit {at}, {bad:?}");
            held_and_nothing_written(&first, &what);
            let read = covered(first.hit.expect("the read that lied"), &base.slot);
            longest = longest.max(read.len());
            assert!(read.contains(&unit), "{what}: {read:?}");
            assert_eq!(first.applied, 1, "{what}");
            for unit in &base.slot {
                let twice = usize::from(read.contains(unit));
                assert_eq!(issues(&first, *unit), 1 + twice, "{what}: unit {unit}");
            }
            let warm = refusal_of(&first).warm;
            assert_eq!(
                (
                    warm.failed_units,
                    warm.unread_units as usize,
                    warm.disputed_units as usize
                ),
                (0, read.len(), read.len()),
                "{what}"
            );
            assert_eq!(tally(next.ran(), &held, &base.ever), whole(&held), "{what}");
            assert_eq!(firing(&next.ran().entries), NONE, "{what}");
        }
        assert_eq!(
            longest > 1,
            units > 1,
            "reads of {units} units: a read carries several units of the slot"
        );
    }
}

#[test]
fn one_misread_of_a_journal_read_of_one_two_or_four_blocks_holds_the_start_and_costs_no_record() {
    let base = base(1);
    let blocks: Vec<u64> = (base.certified.iter().copied())
        .chain(base.later.iter().copied())
        .chain([base.last, base.unwritten])
        .collect();
    for units in READS {
        let mut longest = 0;
        for (unit, bad) in (blocks.iter())
            .flat_map(|unit| [(*unit, Bad::Lying), (*unit, Bad::Other(base.slot[0]))])
        {
            let what = format!("reads of {units} blocks, unit {unit}, {bad:?}");
            let mut world = base.world.fork();
            let lied = (unit, Form::Once(bad));
            let incs = with_reads(units, || recover(&mut world, lied, [2, 0]));
            held_and_nothing_written(&incs[0], &what);
            let read = covered(incs[0].hit.expect("the read that lied"), &blocks);
            longest = longest.max(read.len());
            assert!(read.contains(&unit), "{what}: {read:?}");
            assert_eq!(incs[0].applied, 1, "{what}");
            for block in &read {
                assert_eq!(issues(&incs[0], *block), 2, "{what}: block {block}");
            }
            let warm = refusal_of(&incs[0]).warm;
            assert!(warm.disputed_blocks > 0, "{what}");
            assert_eq!(warm.disputed_blocks, warm.suffix_missed, "{what}");
            serves_warm(&incs[1], &base, &what);
        }
        assert_eq!(
            longest > 1,
            units > 1,
            "reads of {units} blocks: a read carries several blocks of the suffix"
        );
    }
}

#[test]
fn one_misread_of_the_second_issue_of_the_read_that_holds_the_log_s_end_holds_the_start_and_costs_no_record()
 {
    let base = base(1);
    for units in READS {
        for bad in [Bad::Lying, Bad::Other(base.slot[0])] {
            let what = format!("reads of {units} blocks, {bad:?}");
            let mut world = base.world.fork();
            let lied = (base.unwritten, Form::Second(bad));
            let incs = with_reads(units, || recover(&mut world, lied, [2, 0]));
            held_and_nothing_written(&incs[0], &what);
            assert_eq!(
                (incs[0].applied, issues(&incs[0], base.unwritten)),
                (1, 2),
                "{what}: the second issue lied"
            );
            let warm = refusal_of(&incs[0]).warm;
            assert!(warm.disputed_blocks > 0, "{what}");
            serves_warm(&incs[1], &base, &what);
        }
    }
}

#[test]
fn a_restart_with_no_fault_reads_each_unit_once_and_each_block_from_the_tail_to_the_recorded_end_twice()
 {
    let base = base(1);
    let mut reads = base.reads.clone();
    reads.sort_unstable();
    let twice: Vec<u64> = (reads.windows(2))
        .filter(|pair| pair[0] == pair[1])
        .map(|pair| pair[0])
        .collect();
    assert_eq!(twice, base.tail, "{reads:?}");
    let suffix = base.certified.len() + base.later.len() + 1 + base.tail.len();
    let parts = [
        2,
        base.slot.len(),
        suffix,
        base.world.held.len(),
        base.tail.len(),
    ];
    assert_eq!(
        parts,
        [2, 2, 11, 5, 4],
        "the roots, the slot's units, the suffix's blocks and one payload unit an object, each read once, and the \
         blocks from the tail to the recorded end, each read once more"
    );
    assert_eq!(reads.len(), parts.iter().sum::<usize>(), "{reads:?}");
}

#[test]
fn damaged_blocks_ahead_of_a_last_block_misread_once_hold_the_start_and_the_next_start_drops_the_checkpoint()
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
                let starts = [2 + usize::try_from(applied).unwrap(), 0];
                let incs = with_reads(1, || recover(&mut world, (unit, form), starts));
                assert_eq!(incs[0].applied, applied, "{what}");
                if applied > 0 {
                    held_and_nothing_written(&incs[0], &what);
                    assert_eq!(refusal_of(&incs[0]).warm.disputed_blocks, 1, "{what}");
                }
                let first = &incs[usize::try_from(applied).unwrap()];
                assert!(
                    first.held_on("Unloadable(StaleWrite)", ("Drop", "Dropped")),
                    "{what}"
                );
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

pub(super) fn keep_beside(media: &Media, block: &[u8]) -> u64 {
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
            (2, 2),
            "{what}: no read is issued a third time"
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
        assert_eq!(fired, held_rows(first.end()), "{what}");
        assert_eq!(incs.len(), 2, "{what}");
        assert_eq!(
            tally(incs[1].ran(), &base.world.held, &base.ever),
            whole(&base.world.held),
            "{what}: the next start serves the second publication"
        );
    }
}

struct Capturing;

impl Capturing {
    fn set() -> Self {
        crate::host::serve::loop_tests::CAPTURES.set(true);
        Self
    }
}

impl Drop for Capturing {
    fn drop(&mut self) {
        crate::host::serve::loop_tests::CAPTURES.set(false);
    }
}

const SETTLED: Plan = Plan {
    keys: WIDE,
    gets: Gets::Settled,
    ..VERIFY
};

fn unreadable(unit: u64) -> Option<ReadFault> {
    Some(ReadFault {
        unit,
        bad: Bad::Unreadable,
        second: None,
        times: u64::MAX,
        skip: 0,
    })
}

fn damaged_at_rest(base: &Roomy, unit: u64) -> Tally {
    let mut world = base.world.fork();
    damage(&world.volume.1, unit, Rest::Zero);
    let damaged = world.incarnate(Identity::owner(), READ, None);
    let cost = tally(damaged.ran(), &base.world.held, &base.ever);
    let losses = Tally {
        hits: cost.hits,
        lost: cost.lost.clone(),
        ..Tally::default()
    };
    assert!(
        cost == losses && cost.hits > 0 && !cost.lost.is_empty(),
        "premise: the unit damaged at rest costs the objects with a row on it and no other: {cost:?}"
    );
    cost
}

#[test]
fn a_data_unit_the_device_cannot_read_costs_what_the_same_unit_damaged_costs_and_its_rows_stay_lost_at_later_starts()
 {
    let _capturing = Capturing::set();
    let once = |plan: Plan| Plan { once: true, ..plan };
    let base = roomy_by(1, once(GROW));
    let held = base.world.held.clone();
    for at in [1, 2] {
        let unit = base.slot[at];
        let cost = damaged_at_rest(&base, unit);
        for (standby, units) in [(false, 1), (false, 4), (true, 1)] {
            let what = format!("data unit {at}, standby {standby}, reads of {units} units");
            let mut world = base.world.fork();
            let identity = match standby {
                true => Identity::standby(),
                false => Identity::owner(),
            };
            if standby {
                world.take_over();
            }
            let (first, next) = with_reads(units, || {
                let first = world.incarnate(identity, once(SETTLED), unreadable(unit));
                (first, world.incarnate(identity, READ, None))
            });
            let ran = first.ran();
            let early: Vec<_> = (ran.early.iter())
                .filter(|(_, got)| !matches!(got, Ok(None)))
                .map(|(n, got)| (*n, got.clone().map(drop)))
                .collect();
            let contended = Err("Pressure(Contended)".to_owned());
            assert!(
                !early.is_empty() && early.iter().all(|(_, got)| *got == contended),
                "{what}: no restored entry is served while the replacement is unpublished: {early:?}"
            );
            assert_eq!(
                tally(ran, &held, &base.ever),
                cost,
                "{what}: behind the replacement the tenure serves what the damaged unit leaves"
            );
            let named = |record: &ShardRecord| record.checkpoint.map(|named| named.slot);
            assert!(
                ran.publications >= 1 && named(&first.after) != named(&first.before),
                "{what}: the tenure published another slot: {:?}",
                first.after.checkpoint
            );
            let warm = ran.warm.as_ref().expect("the load's report").warm;
            assert_eq!(
                (warm.failed_units, warm.unread_units, warm.installed),
                (0, 1, cost.hits),
                "{what}"
            );
            let fired = firing(&ran.entries);
            assert!(
                fired.contains(&("retention-damage", 1)),
                "{what}: {fired:?}"
            );
            assert!(
                (first.wrote.iter()).all(|(start, units)| !(*start..start + units).contains(&unit)),
                "{what}: no write reaches the unit"
            );
            let again = next.ran();
            assert_eq!(
                tally(again, &held, &base.ever),
                cost,
                "{what}: the unit reads well at the next start and no row of it returns"
            );
            let warm = again.warm.as_ref().expect("the load's report").warm;
            assert_eq!(
                (warm.unread_units, warm.installed),
                (0, cost.hits),
                "{what}"
            );
            assert_eq!(firing(&again.entries), NONE, "{what}");
        }
    }
}

#[test]
fn a_tenure_stopped_before_its_replacement_leaves_the_slot_named_and_an_acknowledged_invalidate_of_a_lost_key_holds()
 {
    let _capturing = Capturing::set();
    let base = roomy(1);
    let unit = base.slot[1];
    let invalidated = damaged_at_rest(&base, unit).lost[0];
    let stopped = Plan {
        keys: WIDE,
        gets: Gets::Cut(Some(invalidated)),
        ..VERIFY
    };
    let mut world = base.world.fork();
    let first = world.incarnate(Identity::owner(), stopped, unreadable(unit));
    let ran = first.ran();
    assert_eq!(
        (ran.cut, ran.publications),
        (Some((true, Some(true))), 0),
        "premise: the tenure stops with its replacement unpublished and the INVALIDATE acknowledged"
    );
    assert_eq!(
        first.after.checkpoint, first.before.checkpoint,
        "the record names the slot the tenure loaded"
    );
    let mut ledger = base.world.held.clone();
    ledger.remove(&invalidated);
    let next = world.incarnate(Identity::owner(), READ, None);
    assert_eq!(
        tally(next.ran(), &ledger, &base.ever),
        whole(&ledger),
        "the unit reads well: every row of the slot loads but the invalidated key's"
    );
}

#[test]
fn no_start_serves_a_lost_key_s_row_behind_a_fill_of_the_key_and_no_fill_is_taken_while_the_replacement_is_owed()
 {
    let _capturing = Capturing::set();
    let base = roomy(1);
    let unit = base.slot[1];
    let key = *(damaged_at_rest(&base, unit).lost.last()).expect("a lost key");
    let refilling = Plan {
        keys: WIDE,
        gets: Gets::Refill(key),
        ..VERIFY
    };
    let mut world = base.world.fork();
    let first = world.incarnate(Identity::owner(), refilling, unreadable(unit));
    let ran = first.ran();
    let (filled, removed) = (ran.refill.clone()).expect("the tenure reached Live");
    assert_eq!(
        (ran.publications, first.after.checkpoint),
        (0, first.before.checkpoint),
        "premise: the tenure stops with its replacement unpublished, and the record names the slot it loaded"
    );
    let mut ledger = base.world.held.clone();
    if filled.is_ok() {
        assert!(removed, "premise: the tenure removed the fill it published");
        ledger.remove(&key);
    }
    let next = world.incarnate(Identity::owner(), READ, None);
    assert_eq!(
        tally(next.ran(), &ledger, &base.ever),
        whole(&ledger),
        "the unit reads well at the next start: no row returns that a published fill of its key superseded"
    );
    assert_eq!(
        (filled, removed),
        (Err("Bootstrapping".to_owned()), false),
        "no fill is taken while the replacement is unacknowledged"
    );
}

#[test]
fn a_capture_start_refused_for_want_of_a_slot_while_the_replacement_is_owed_ends_the_tenure_with_a_rerun()
 {
    let _capturing = Capturing::set();
    let base = roomy(1);
    let held = base.world.held.clone();
    let unit = base.slot[1];
    let cost = damaged_at_rest(&base, unit);
    let slots = u64::from(layout().slots);
    let unit_writes = Defect {
        unit: FIRST_SLOT_UNIT,
        span: layout().units - region() - FIRST_SLOT_UNIT,
        reads: false,
        writes: true,
        times: u64::MAX,
    };
    let owed = Plan {
        keys: WIDE,
        gets: Gets::Owed(12_000),
        ..VERIFY
    };
    let mut world = base.world.fork();
    let faults = (unreadable(unit), Some(unit_writes));
    let first = world.incarnate_over(Identity::owner(), owed, faults);
    let ran = first.ran();
    let captures = ran.entries.last().expect("a report entry").captures;
    assert_eq!(
        (captures.abandoned, ran.publications),
        (Some(slots - 1), 0),
        "premise: each pass ends abandoned behind a failed unit write until no slot is free: {captures:?}"
    );
    assert!(
        captures.refused >= Some(1),
        "premise: a start is refused for want of a slot: {captures:?}"
    );
    assert_eq!(
        ran.exit,
        Exit::Rerun(crate::host::Rerun::Withdrawn),
        "the tenure ends with a rerun: no start of it can replace the slot"
    );
    assert_eq!(first.after.checkpoint, first.before.checkpoint);
    let next = world.incarnate(Identity::owner(), SETTLED, unreadable(unit));
    let again = next.ran();
    let named = |record: &ShardRecord| record.checkpoint.map(|named| named.slot);
    assert!(
        again.publications >= 1 && named(&next.after) != named(&next.before),
        "the next tenure starts with every other slot free and publishes its replacement: {:?}",
        next.after.checkpoint
    );
    assert_eq!(
        tally(again, &held, &base.ever),
        cost,
        "behind the replacement the next tenure serves what the damaged unit leaves"
    );
    let spent = [first.after.attempts, next.after.attempts].map(|at| at - first.before.attempts);
    assert_eq!(spent, [1, 2], "each start spends one attempt of the record");
    for (ran, what) in [
        (ran, "the tenure that ends with a rerun"),
        (again, "the next"),
    ] {
        let fired = firing(&ran.entries);
        assert!(
            fired.contains(&("retention-damage", 1)),
            "{what}: {fired:?}"
        );
    }
}

#[test]
fn three_starts_in_a_row_that_can_start_no_pass_each_page_once_behind_reports_that_read_served() {
    use crate::failover::report::alarm_tests::{catalog, row};
    use crate::failover::report::status::serves;
    use crate::failover::report::{Damage, Hold, Metadata};
    use crate::failover::serving::State;

    let _capturing = Capturing::set();
    let base = roomy(1);
    let unit = base.slot[1];
    let cost = damaged_at_rest(&base, unit);
    let unit_writes = Defect {
        unit: FIRST_SLOT_UNIT,
        span: layout().units - region() - FIRST_SLOT_UNIT,
        reads: false,
        writes: true,
        times: u64::MAX,
    };
    let owed = Plan {
        keys: WIDE,
        gets: Gets::Owed(12_000),
        ..VERIFY
    };
    let mut world = base.world.fork();
    let named = shard_record(&world.volume.0);
    let rows = catalog();
    let mut spent = Vec::new();
    for start in 1..=3 {
        let faults = (unreadable(unit), Some(unit_writes));
        let inc = world.incarnate_over(Identity::owner(), owed, faults);
        let ran = inc.ran();
        let rerun = Exit::Rerun(crate::host::Rerun::Withdrawn);
        assert_eq!(
            ran.exit, rerun,
            "start {start}: the tenure ends with a rerun"
        );
        assert_eq!(
            (ran.publications, inc.after.checkpoint, inc.after.cut),
            (0, named.checkpoint, named.cut),
            "start {start}: the record names the slot and the cut each start loads"
        );
        let warm = ran.warm.as_ref().expect("the load's report").warm;
        assert_eq!(
            (warm.unread_units, warm.installed),
            (1, cost.hits),
            "start {start}: the start loads warm and counts the unit unread"
        );
        let early = (ran.early.iter()).filter(|(_, got)| !matches!(got, Ok(None)));
        let early: Vec<_> = early.map(|(n, got)| (*n, got.clone().map(drop))).collect();
        let contended = Err("Pressure(Contended)".to_owned());
        assert!(
            !early.is_empty() && early.iter().all(|(_, got)| *got == contended),
            "start {start}: a GET of a restored entry answers contended: {early:?}"
        );
        for (at, entry) in ran.entries.iter().enumerate() {
            let state = (entry.serving, entry.withheld, entry.refusal, entry.hold);
            let admitted = (Some(State::Serving), false, None, Some(Hold::Clear));
            assert_eq!(state, admitted, "start {start}, report {at}");
            assert!(
                serves(entry) && entry.metadata == Some(Metadata::Open),
                "start {start}, report {at}: the zone's unserved clock reads this report served"
            );
            let lost = entry
                .retention
                .map(|kept| (kept.first_damage, kept.unread_units));
            assert_eq!(
                (entry.publication_due, entry.served, lost),
                (Some(true), Some(0), Some((Some(Damage::Unread), 1))),
                "start {start}, report {at}: the report holds an owed publication, no completed read and the \
                 unread unit, and no field of it names what refuses the start of a pass"
            );
        }
        let last = ran.entries.last().expect("a report entry").captures;
        assert!(
            last.refused >= Some(1) && last.abandoned == Some(u64::from(layout().slots) - 1),
            "start {start}: the last report counts the refused start: {last:?}"
        );
        let mut fired = firing(&ran.entries);
        let failed = fired.iter().position(|(id, _)| *id == "write-failed");
        let failed = failed.map(|at| fired.remove(at));
        assert!(
            failed.is_some_and(|(_, count)| count >= 1),
            "start {start}: the unit writes the device refuses fire the row of failed writes"
        );
        let pages = (fired.iter()).filter(|(id, _)| row(&rows, id)["severity"] == "page");
        let pages: Vec<_> = pages.copied().collect();
        assert_eq!(
            (fired.as_slice(), pages.as_slice()),
            (
                &[("retention-damage", 1), ("replacement-refused", 1)][..],
                &[("replacement-refused", 1)][..]
            ),
            "start {start}: the rows that fire in the tenure's {} reports, and the one of them that pages",
            ran.entries.len()
        );
        let risen = ran
            .entries
            .iter()
            .position(|entry| entry.captures.refused >= Some(1));
        assert_eq!(
            risen,
            Some(ran.entries.len() - 1),
            "start {start}: the page's rise stands on the tenure's last report"
        );
        spent.push(inc.after.attempts - named.attempts);
    }
    assert_eq!(spent, [1, 2, 3], "each start spends one attempt");
}

/// One tenure's statuses as the host agent takes them, from the tenure of
/// `three_starts_in_a_row_that_can_start_no_pass_each_page_once_behind_reports_that_read_served`: an entry ahead
/// of the refused start, and the last entry, which counts it.
struct RefusedEnd {
    early: VolumeEntry,
    last: VolumeEntry,
}

impl RefusedEnd {
    fn of_the_ground_s_tenure() -> Self {
        let base = roomy(1);
        let unit = base.slot[1];
        let unit_writes = Defect {
            unit: FIRST_SLOT_UNIT,
            span: layout().units - region() - FIRST_SLOT_UNIT,
            reads: false,
            writes: true,
            times: u64::MAX,
        };
        let owed = Plan {
            keys: WIDE,
            gets: Gets::Owed(12_000),
            ..VERIFY
        };
        let mut world = base.world.fork();
        let faults = (unreadable(unit), Some(unit_writes));
        let inc = world.incarnate_over(Identity::owner(), owed, faults);
        let entries = &inc.ran().entries;
        let early = (entries.iter().copied()).find(|entry| entry.captures.refused == Some(0));
        let early = early.expect("premise: an entry of the tenure ahead of its refused start");
        let last = *entries.last().expect("a report entry");
        assert!(
            last.captures.refused >= Some(1) && last.publication_due == Some(true),
            "premise: the tenure's last entry counts the refused start beside an owed publication"
        );
        Self { early, last }
    }

    /// Runs `starts` tenures, each `life_us` long with a status a second and the next start's first status
    /// `gap_us` behind its last, through an agent that seals every 10 s, the first start `phase_us` behind the
    /// agent's first turn. One more start's first status follows the last tenure. Returns the sealed reports
    /// whose entry counts a refused start, the firings of `replacement-refused` over every sealed report, and the
    /// longest time from a tenure's last status to the seal of the report that counts its refused start.
    fn looped(
        &self,
        (life_us, gap_us): (u64, u64),
        phase_us: u64,
        starts: u32,
    ) -> (usize, usize, u64) {
        use crate::failover::report::Phase;
        use crate::host::agent::tests::{OWN, record};
        use crate::host::link::{Incarnation, Status};
        use crate::net::ownership::ActivatedEpoch;

        const S: u64 = 1_000_000;
        const PERIOD: u64 = 10 * S;

        let (generation, first_epoch) = self.early.tenure.expect("an activated tenure");
        let records = [record(1, OWN, None)];
        let (shard, volume) = (records[0].shard, records[0].active);
        let run = |k: u32| {
            (
                1_000 + k,
                Incarnation::new(u64::from(k) + 1).expect("an incarnation"),
            )
        };
        let starting = |k: u32| Status::idle(shard, volume, run(k), Phase::Starting);
        let mut statuses: Vec<(u64, Status)> = Vec::new();
        let mut ends: Vec<u64> = Vec::new();
        let mut start = phase_us;
        for k in 0..starts {
            let epoch = ActivatedEpoch::new(first_epoch.get() + 2 * k).expect("an even epoch");
            let tenure = Some((generation, epoch));
            let serving = |entry: VolumeEntry| Status {
                tenure,
                entry: Some(VolumeEntry {
                    shard,
                    volume,
                    tenure,
                    ..entry
                }),
                ..Status::idle(shard, volume, run(k), Phase::Serving)
            };
            statuses.push((start, starting(k)));
            let seconds = (1..life_us.div_ceil(S)).map(|second| start + second * S);
            statuses.extend(seconds.map(|at| (at, serving(self.early))));
            statuses.push((start + life_us, serving(self.last)));
            ends.push(start + life_us);
            start += life_us + gap_us;
        }
        statuses.push((start, starting(starts)));
        let reports = sealed_each_ten_seconds(&records, &statuses, start + 2 * PERIOD);
        let (mut carrying, mut longest) = (0, 0);
        for (now, entries) in &reports {
            let counts = |entry: &VolumeEntry| entry.captures.refused >= Some(1);
            if entries.iter().any(counts) {
                let ended = ends.get(carrying).copied().unwrap_or(0);
                longest = longest.max(now.saturating_sub(ended));
                carrying += 1;
            }
        }
        (carrying, refusal_pages(&reports), longest)
    }
}

fn sealed_each_ten_seconds(
    records: &[ShardRecord],
    statuses: &[(u64, crate::host::link::Status)],
    until_us: u64,
) -> Vec<(u64, Vec<VolumeEntry>)> {
    use crate::failover::detect::tests::clock;
    use crate::failover::report::Reader;
    use crate::host::agent::tests::{agent_reporting_each, directory, placement, reader_key};
    use crate::host::agent::{Inputs, Synced};

    const TURN: u64 = 200_000;
    let placement = placement();
    let listed = directory(1, &placement);
    let mut agent = agent_reporting_each(10_000_000);
    let mut reader = Reader::default();
    let (mut next, mut reports) = (0, Vec::new());
    for turn in 0..=until_us / TURN {
        let now = turn * TURN;
        let due = statuses[next..].iter().take_while(|(at, _)| *at <= now);
        let due: Vec<_> = due.map(|(_, status)| *status).collect();
        next += due.len();
        let sync = (turn == 0).then_some(Synced {
            records,
            directory: &listed,
        });
        let inputs = Inputs {
            statuses: &due,
            sync,
            clock: clock(now),
            ..Inputs::NONE
        };
        if let Some(report) = agent.turn(now, inputs).report {
            let sealed = reader.accept(&report, reader_key).expect("a sealed report");
            reports.push((now, sealed.entries.clone()));
        }
    }
    reports
}

/// `refusal_pages` treats `reports` as host 1's report stream in slice order and counts `replacement-refused`
/// firings.
fn refusal_pages(reports: &[(u64, Vec<VolumeEntry>)]) -> usize {
    use crate::failover::report::alarm_tests::controls::{self, Step};
    use crate::failover::report::alarm_tests::{Deltas, catalog, evaluate, row};

    let step = |(_, entries): &(u64, Vec<VolumeEntry>)| Step::Report {
        host: 1,
        state: Box::new(controls::host_state()),
        entries: entries.clone(),
    };
    let steps: Vec<Step> = reports.iter().map(step).collect();
    let (inputs, refused) = controls::sealed(&steps);
    assert_eq!(refused, [], "every report of the agent is accepted");
    let page = row(&catalog(), "replacement-refused");
    evaluate(&page, &inputs, Deltas::ResetAware).len()
}

/// A tenure ends on a refused capture start at 12 s. The next start's first status takes the tenure's row at 13 s,
/// and the next start ends early with the exit label `held` at 14 s. All three statuses arrive between the seals of
/// 10 s and 20 s. The agent gives the ended tenure's last entry priority at the 20 s seal, and the entry's count of
/// refused starts pages once. The report of 30 s carries the held start's final entry. Every report holds at most
/// one entry of the volume.
#[test]
fn a_start_that_ends_held_ahead_of_the_seal_leaves_the_refused_tenure_s_last_status_for_that_seal()
{
    use crate::failover::report::{Ended, Phase, RecordedRole};
    use crate::host::agent::tests::{OWN, record};
    use crate::host::link::{Incarnation, Status};

    const S: u64 = 1_000_000;
    let _capturing = Capturing::set();
    let end = RefusedEnd::of_the_ground_s_tenure();
    let records = [record(1, OWN, None)];
    let (shard, volume) = (records[0].shard, records[0].active);
    let tenure = end.early.tenure;
    let run = |k: u64| {
        (
            1_000 + k as u32,
            Incarnation::new(k + 1).expect("an incarnation"),
        )
    };
    let serving = |entry: VolumeEntry| Status {
        tenure,
        entry: Some(VolumeEntry {
            shard,
            volume,
            tenure,
            ..entry
        }),
        ..Status::idle(shard, volume, run(0), Phase::Serving)
    };
    let held = Status {
        entry: Some(VolumeEntry {
            role: Some(RecordedRole::Owner),
            ..VolumeEntry::unobserved(volume, shard)
        }),
        ended: Some(Ended::Held),
        ..Status::idle(shard, volume, run(1), Phase::Recovering)
    };
    let mut statuses = vec![(S, Status::idle(shard, volume, run(0), Phase::Starting))];
    statuses.extend((2..=11).map(|second| (second * S, serving(end.early))));
    statuses.push((12 * S, serving(end.last)));
    statuses.push((13 * S, Status::idle(shard, volume, run(1), Phase::Starting)));
    statuses.push((14 * S, held));
    let reports = sealed_each_ten_seconds(&records, &statuses, 40 * S);
    let refused = |entry: &VolumeEntry| entry.captures.refused >= Some(1);
    let final_held = |entry: &VolumeEntry| {
        (entry.tenure, entry.phase, entry.ended)
            == (None, Some(Phase::Recovering), Some(Ended::Held))
    };
    let carried: Vec<(u64, usize, bool, bool)> = (reports.iter())
        .map(|(at, entries)| {
            let (last, ended) = (entries.iter().any(refused), entries.iter().any(final_held));
            (at / S, entries.len(), last, ended)
        })
        .collect();
    assert_eq!(
        carried[1..],
        [
            (10, 1, false, false),
            (20, 1, true, false),
            (30, 1, false, true),
            (40, 0, false, false)
        ],
        "each report's second, its entries, whether one counts the refused start and whether one is the held \
         start's final entry"
    );
    assert_eq!(
        refusal_pages(&reports),
        1,
        "the ended tenure's refused start pages once"
    );
}

/// Each tenure of a loop of starts that end on a refused capture start pages once, wherever the agent's seals
/// fall in the tenure: 200 starts a cycle of 180 s apart, a whole multiple of the report period, at each of the ten
/// phases of the seal, and 20 starts at each phase of the cycles of 65, 70 and 185 s, each tenure's count in the
/// first report sealed behind its last status. An agent that seals the
/// status standing at the seal alone seals no last status at the phases whose seals fall outside the span between
/// a tenure's last status and the next start's first, and pages nobody there.
#[test]
fn a_loop_of_refused_starts_in_step_with_the_reports_pages_once_a_tenure_at_each_phase_of_the_seal()
{
    const S: u64 = 1_000_000;
    let _capturing = Capturing::set();
    let end = RefusedEnd::of_the_ground_s_tenure();
    for (cycle, starts) in [(180, 200_u32), (65, 20), (70, 20), (185, 20)] {
        for phase in 0..10 {
            let (carrying, pages, longest) =
                end.looped(((cycle - 2) * S, 2 * S), phase * S, starts);
            let each = starts as usize;
            assert_eq!(
                (carrying, pages, longest <= 10 * S),
                (each, each, true),
                "a cycle of {cycle} s, the first start {phase} s behind the agent's first seal: {starts} starts \
                 in a row end on a refused capture start"
            );
        }
    }
}

/// A loop out of step with the reports: 50 starts 184.2 s apart, whose seals fall inside the span behind a tenure's
/// last status at some starts and outside it at the rest. Each tenure's refused start stands in one sealed report
/// and pages once: an agent that keeps a last status that a report has carried seals it a second time.
#[test]
fn a_loop_of_refused_starts_out_of_step_with_the_reports_seals_each_tenure_s_last_status_once() {
    const S: u64 = 1_000_000;
    let _capturing = Capturing::set();
    let end = RefusedEnd::of_the_ground_s_tenure();
    for phase in [0, 3, 7] {
        let (carrying, pages, longest) = end.looped((183 * S, 6 * S / 5), phase * S, 50);
        assert_eq!(
            (carrying, pages, longest <= 10 * S),
            (50, 50, true),
            "the first start {phase} s behind the agent's first seal"
        );
    }
}
