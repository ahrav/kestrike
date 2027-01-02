use super::*;
use crate::failover::records::{NamedCheckpoint, UNIT_ENTRIES};
use crate::failover::report::Damage;
use crate::failover::sim::on_threads;
use crate::storage::volume_fixture::{MAINTENANCE_COUNT, MAINTENANCE_LEN, RECOVERY_ROOM};

const WIDE: u8 = 48;

const GROW: Plan = Plan {
    keys: WIDE,
    fill_to: 46,
    ..Plan::of(3_000, 130)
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

fn wide(seed: u64, grow: Plan) -> (World, Ever, bool) {
    let mut world = World::seeded(seed);
    let mut ever = Ever::new();
    for _ in 0..8 {
        let built = world.incarnate(Identity::owner(), grow, None);
        let ran = built.ran();
        assert_eq!(ran.exit, Exit::Stopped);
        ever.extend(ran.ever.iter().cloned());
        let (head, durable) = ran.log.expect("the building tenure's log");
        if named_slot(&built.after).is_some() && head == durable {
            return (world, ever, ran.turns);
        }
    }
    panic!("no building tenure of seed {seed} left a slot of two data units");
}

struct Roomy {
    world: World,
    ever: Ever,
    slot: [u64; 3],
    turned: bool,
}

fn roomy(seed: u64) -> Roomy {
    roomy_by(seed, GROW)
}

fn roomy_by(seed: u64, grow: Plan) -> Roomy {
    let (mut world, mut ever, turned) = wide(seed, grow);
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
    Roomy {
        world,
        ever,
        slot,
        turned,
    }
}

struct Lengths(u32, usize, u32);

impl Drop for Lengths {
    fn drop(&mut self) {
        MAINTENANCE_LEN.set(self.0);
        RECOVERY_ROOM.set(self.1);
        MAINTENANCE_COUNT.set(self.2);
    }
}

pub(in crate::host::duties) fn with_reads<R>(units: u32, run: impl FnOnce() -> R) -> R {
    with_pool((1, units), run)
}

/// Runs `run` over a maintenance pool of `count` buffers of `units` units each.
pub(in crate::host::duties) fn with_pool<R>(
    (count, units): (u32, u32),
    run: impl FnOnce() -> R,
) -> R {
    let _before = Lengths(
        MAINTENANCE_LEN.replace(units * IO_UNIT as u32),
        RECOVERY_ROOM.replace(4 * units as usize),
        MAINTENANCE_COUNT.replace(count),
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
    on_case_threads(SEEDS.len(), |at| {
        let seed = SEEDS[at];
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
    });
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
    on_case_threads(READS.len(), |at| {
        let base = base(1);
        let blocks: Vec<u64> = (base.certified.iter().copied())
            .chain(base.later.iter().copied())
            .chain([base.last, base.unwritten])
            .collect();
        let units = READS[at];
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
    });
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
        [2, 2, 12, 5, 4],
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
        ..Plan::of(3_000, 30)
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

fn unit_writes_fail() -> Defect {
    Defect {
        unit: FIRST_SLOT_UNIT,
        span: layout().units - region() - FIRST_SLOT_UNIT,
        reads: false,
        writes: true,
        times: u64::MAX,
        bad: Bad::Failed,
        least: 1,
    }
}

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
fn a_data_unit_no_read_returns_holds_each_start_and_the_start_that_reads_it_serves_the_whole_ledger()
 {
    a_data_unit_no_read_returns_holds_each_start(false);
}

#[test]
fn a_data_unit_no_read_returns_behind_tenures_that_turned_holds_each_start_and_no_object_is_lost() {
    a_data_unit_no_read_returns_holds_each_start(true);
}

fn told_of_held_starts(starts: &[Vec<VolumeEntry>], clear: VolumeEntry, case: &str) {
    let held: Vec<VolumeEntry> = (starts.iter())
        .map(|entries| *entries.last().expect("a start's entry"))
        .collect();
    assert_eq!(
        firing(&held),
        [("load-refused", 1), ("retention-damage", held.len())],
        "{case}: one evaluation over the whole hold, whose reports carry the refusal without a break"
    );
    let broken: Vec<VolumeEntry> = held.iter().flat_map(|entry| [*entry, clear]).collect();
    assert_eq!(
        firing(&broken),
        [
            ("load-refused", held.len()),
            ("retention-damage", held.len())
        ],
        "{case}: one evaluation over the same starts with an entry of no refusal behind each"
    );
}

fn a_data_unit_no_read_returns_holds_each_start(turned: bool) {
    let _capturing = Capturing::set();
    let fills = Plan {
        once: !turned,
        ..GROW
    };
    let base = roomy_by(1, fills);
    assert_eq!(
        base.turned, turned,
        "premise: the log of the tenure that built the ledger turned where the plan asks it to"
    );
    let held = base.world.held.clone();
    for at in [1_u32, 2] {
        let unit = base.slot[at as usize];
        for (standby, units) in [(false, 1), (false, 4), (true, 1), (true, 4)] {
            let case = format!(
                "turned {turned}, data unit {at}, standby {standby}, reads of {units} units"
            );
            let mut world = base.world.fork();
            let identity = match standby {
                true => Identity::standby(),
                false => Identity::owner(),
            };
            if standby {
                world.take_over();
            }
            let named = shard_record(&world.volume.0).checkpoint;
            let mut sealed = Vec::new();
            for start in 1..=3 {
                let what = format!("{case}, start {start}");
                let first =
                    with_reads(units, || world.incarnate(identity, fills, unreadable(unit)));
                held_and_nothing_written(&first, &what);
                assert_eq!(first.after.checkpoint, named, "{what}");
                let warm = refusal_of(&first).warm;
                let unread = if units == 4 { 3 - at } else { 1 };
                assert_eq!(
                    (warm.failed_units, warm.unread_units, warm.installed),
                    (0, unread, 0),
                    "{what}: the unit, and each unit of its window that the load reads no further"
                );
                assert_eq!(warm.first_unread_unit, Some(at), "{what}");
                let fired = firing(&first.end().entries);
                assert_eq!(
                    fired,
                    [("load-refused", 1), ("retention-damage", 1)],
                    "{what}: a person is told of the hold at each start"
                );
                let (_, alone) = slot_reads(&first, base.slot);
                let of_unit = alone.iter().filter(|read| **read == (unit, 1)).count();
                assert_eq!(of_unit, 1, "{what}: one read of the unit alone a start");
                sealed.push(first.end().entries.clone());
            }
            let next = with_reads(units, || world.incarnate(identity, READ, None));
            assert_eq!(
                tally(next.ran(), &held, &base.ever),
                whole(&held),
                "{case}: the unit reads, and each key has its newest bytes"
            );
            assert_eq!(firing(&next.ran().entries), NONE, "{case}");
            told_of_held_starts(
                &sealed,
                *next.ran().entries.last().expect("an entry"),
                &case,
            );
        }
    }
}

#[test]
fn a_data_unit_no_read_returns_holds_beside_stable_damage_which_alone_costs_its_rows_once_it_reads()
{
    let _capturing = Capturing::set();
    let base = roomy(1);
    let held = base.world.held.clone();
    let [counts, data, unread] = base.slot;
    for (index, damaged) in [(0, counts), (1, data)] {
        for (standby, units) in [(false, 1), (false, 4), (true, 1), (true, 4)] {
            let case = format!("damaged unit {damaged}, standby {standby}, reads of {units} units");
            let mut world = base.world.fork();
            damage(&world.volume.1, damaged, Rest::Zero);
            let identity = match standby {
                true => Identity::standby(),
                false => Identity::owner(),
            };
            if standby {
                world.take_over();
            }
            for start in 1..=3 {
                let what = format!("{case}, start {start}");
                let first = with_reads(units, || {
                    world.incarnate(identity, GROW, unreadable(unread))
                });
                held_and_nothing_written(&first, &what);
                let narrow = units == 1;
                let warm = refusal_of(&first).warm;
                let (_, alone) = slot_reads(&first, base.slot);
                let of_damaged = alone.iter().filter(|read| **read == (damaged, 1)).count();
                let (account, read, lowest, end) = match narrow {
                    true => ((1, 1, 0), 2, 2, "Nvme(1282)"),
                    false => ((0, 2, 0), 1, index, "Unconfirmed"),
                };
                assert_eq!(
                    (warm.failed_units, warm.unread_units, warm.disputed_units),
                    account,
                    "{what}: the damage counts as a failed check where its confirming command was issued, and its unit as unread where the load held ahead of it"
                );
                assert_eq!(
                    (of_damaged, warm.first_unread_unit),
                    (read, Some(lowest)),
                    "{what}: the reads of the damaged unit alone, and the lowest unread unit"
                );
                let reason = first.end().reason.as_deref().expect("the open's reason");
                assert!(
                    reason.contains(&format!(" first_unit_read={end} ")),
                    "{what}: {reason}"
                );
                let sealed = first.end().entries.last().expect("a start's entry");
                let kept = sealed.retention.expect("the load's account");
                let class = if narrow {
                    Damage::Header
                } else {
                    Damage::Unread
                };
                assert_eq!(
                    (kept.first_damage, kept.failed_units, kept.unread_units),
                    (Some(class), account.0, account.1),
                    "{what}: the entry's account"
                );
            }
            let next = with_reads(units, || world.incarnate(identity, READ, None));
            let cost = match damaged == data {
                true => damaged_at_rest(&base, data),
                false => whole(&held),
            };
            assert_eq!(tally(next.ran(), &held, &base.ever), cost, "{case}");
        }
    }
}

#[test]
fn a_data_unit_no_read_returns_holds_beside_a_neighbor_whose_two_reads_differ_and_both_are_unread()
{
    let _capturing = Capturing::set();
    let base = roomy(1);
    let [_, lower, upper] = base.slot;
    for (unread, neighbor) in [(lower, upper), (upper, lower)] {
        for standby in [false, true] {
            let what = format!("unread unit {unread}, neighbor {neighbor}, standby {standby}");
            let mut world = base.world.fork();
            let identity = match standby {
                true => Identity::standby(),
                false => Identity::owner(),
            };
            if standby {
                world.take_over();
            }
            let lying = Defect {
                unit: neighbor,
                span: 1,
                reads: true,
                writes: false,
                times: 1,
                bad: Bad::Lying,
                least: 1,
            };
            let faults = (unreadable(unread), Some(lying));
            let start = with_reads(1, || world.incarnate_over(identity, GROW, faults));
            held_and_nothing_written(&start, &what);
            let warm = refusal_of(&start).warm;
            assert_eq!(
                (
                    warm.failed_units,
                    warm.unread_units,
                    warm.disputed_units,
                    warm.first_unread_unit
                ),
                (0, 2, 1, Some(1)),
                "{what}: both data units of the slot are unread, and one of them by two reads that differ"
            );
            assert_eq!(
                (issues(&start, unread), issues(&start, neighbor)),
                (1, 2),
                "{what}"
            );
            let reason = start.end().reason.as_deref().expect("the open's reason");
            let first = if unread == lower { "Nvme(1282)" } else { "-" };
            assert!(
                reason.contains(&format!(" first_unit_read={first} ")),
                "{what}: {reason}"
            );
            let next = with_reads(1, || world.incarnate(identity, READ, None));
            assert_eq!(
                tally(next.ran(), &base.world.held, &base.ever),
                whole(&base.world.held),
                "{what}: both units read"
            );
        }
    }
}

#[test]
fn a_tenure_stopped_before_its_replacement_leaves_the_slot_named_and_an_acknowledged_invalidate_of_a_lost_key_holds()
 {
    let base = roomy(1);
    let unit = base.slot[1];
    let invalidated = damaged_at_rest(&base, unit).lost[0];
    let stopped = Plan {
        keys: WIDE,
        gets: Gets::Cut(Some(invalidated)),
        ..VERIFY
    };
    let mut world = base.world.fork();
    damage(&world.volume.1, unit, Rest::Xor);
    let first = world.incarnate(Identity::owner(), stopped, None);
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
    damage(&world.volume.1, unit, Rest::Xor);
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
    let base = roomy(1);
    let unit = base.slot[1];
    let key = *(damaged_at_rest(&base, unit).lost.last()).expect("a lost key");
    let refilling = Plan {
        keys: WIDE,
        gets: Gets::Refill(key, None),
        ..VERIFY
    };
    let mut world = base.world.fork();
    damage(&world.volume.1, unit, Rest::Xor);
    let first = world.incarnate(Identity::owner(), refilling, None);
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
    damage(&world.volume.1, unit, Rest::Xor);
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
fn a_refused_start_that_had_a_failed_slot_read_holds_with_its_checkpoint_named_whatever_its_units_then_returned()
 {
    let _capturing = Capturing::set();
    let mut base = roomy(1);
    let unpublished = Plan {
        keys: WIDE,
        ..Plan::of(super::super::step_tests::NEVER, 40)
    };
    let wrote = base.world.incarnate(Identity::owner(), unpublished, None);
    let suffix = *(wrote.after.ancestry.as_slice().last()).expect("the tenure's suffix");
    let (head, durable) = wrote.ran().log.expect("the tenure's log");
    assert!(
        wrote.after.checkpoint == wrote.before.checkpoint
            && suffix.start + 1 < head
            && head == durable,
        "premise: the slot stays named ahead of two blocks or more: {suffix:?}, head {head}"
    );
    let block = suffix.start;
    let window = Defect {
        unit: base.slot[0],
        span: 3,
        reads: true,
        writes: false,
        times: 1,
        bad: Bad::Unreadable,
        least: 2,
    };
    let rows = [
        (
            "no read fails",
            (None, None),
            ("Unloadable(StaleWrite)", ("Drop", "Dropped")),
            (0, 0),
        ),
        (
            "each unit reads alone",
            (None, Some(window)),
            ("Unloadable(StaleWrite)", ("Hold(Unread)", "Held(Unread)")),
            (0, 1),
        ),
        (
            "a unit that its own read does not return",
            (unreadable(base.slot[1]), None),
            ("Unloadable(Unreadable)", ("Hold(Cause)", "Held(Cause)")),
            (2, 0),
        ),
    ];
    for standby in [false, true] {
        for (row, faults, (outcome, ends), (unread, failed)) in rows {
            let what = format!("{row}, standby {standby}");
            let mut world = base.world.fork();
            damage(&world.volume.1, journal_unit(block), Rest::Xor);
            let identity = match standby {
                true => Identity::standby(),
                false => Identity::owner(),
            };
            if standby {
                world.take_over();
            }
            let start = with_reads(4, || world.incarnate_over(identity, READ, faults));
            assert!(
                start.held_on(outcome, ends),
                "{what}: {:?} {} {}",
                start.end().outcome,
                start.end().verdict,
                start.end().fell
            );
            let warm = refusal_of(&start).warm;
            assert_eq!(
                (warm.unread_units, warm.failed_reads.count()),
                (unread, failed),
                "{what}"
            );
            let reason = start.end().reason.as_deref().expect("the open's reason");
            assert_eq!(
                reason.ends_with(" failed_reads=1 failed_read_units=0"),
                failed == 1,
                "{what}: {reason}"
            );
            if failed + unread == 0 {
                assert_eq!(start.after.checkpoint, None, "{what}");
                continue;
            }
            assert_eq!(
                start.after,
                ShardRecord {
                    attempts: start.before.attempts + 1,
                    binding: start.after.binding,
                    pages: start.after.pages,
                    ..start.before
                },
                "{what}: the start writes its own attempt and coverage alone"
            );
            assert_eq!(start.wrote, Vec::<(u64, u64)>::new(), "{what}");
        }
    }
}

#[test]
fn a_failed_read_of_a_slot_of_one_data_unit_reads_no_unit_alone_and_holds_on_each_host() {
    let _capturing = Capturing::set();
    let base = World::seeded(1);
    let named = shard_record(&base.volume.0)
        .checkpoint
        .expect("a checkpoint");
    assert_eq!(named.units, 2, "premise: unit 0 and one data unit");
    let data_unit = FIRST_SLOT_UNIT + u64::from(named.slot) * u64::from(layout().slot_units) + 1;
    for standby in [false, true] {
        let what = format!("standby {standby}");
        let mut world = base.fork();
        let identity = match standby {
            true => Identity::standby(),
            false => Identity::owner(),
        };
        if standby {
            world.take_over();
        }
        let fault = Form::Once(Bad::Unreadable).fault(data_unit, true);
        let first = with_reads(4, || world.incarnate(identity, VERIFY, fault));
        held_and_nothing_written(&first, &what);
        let (from, count) = first.hit.expect("the failed read");
        assert_eq!(count, 2, "premise: {what}: unit 0 and the one data unit");
        for unit in from..from + count {
            assert_eq!(issues(&first, unit), 1, "{what}: unit {unit}");
        }
        assert_eq!(refusal_of(&first).warm.unread_units, 2, "{what}");
        let next = world.incarnate(identity, VERIFY, None);
        let served = tally(next.ran(), &base.held, &Ever::new());
        assert_eq!(served, whole(&base.held), "{what}: the next start");
    }
}

#[test]
fn an_earlier_checkpoint_s_unit_read_alone_costs_what_the_same_unit_damaged_costs_on_each_host() {
    let _capturing = Capturing::set();
    let base = roomy(1);
    let layout_slot = u64::from(layout().slot_units);
    let slots = (0..u64::from(layout().slots)).map(|slot| FIRST_SLOT_UNIT + slot * layout_slot);
    let named = shard_record(&base.world.volume.0)
        .checkpoint
        .expect("a checkpoint");
    let image = |media: &Media, unit: u64| {
        let from = usize::try_from(unit * UNIT).unwrap();
        media.borrow()[from..from + IO_UNIT].to_vec()
    };
    let mut met = BTreeSet::new();
    for (at, unit) in base.slot.into_iter().enumerate() {
        for earlier in slots.clone().map(|first| first + at as u64) {
            let stale = image(&base.world.volume.1, earlier);
            if earlier == unit || stale.iter().all(|byte| *byte == 0) {
                continue;
            }
            met.insert(at);
            let mut damaged = base.world.fork();
            damage(&damaged.volume.1, unit, Rest::Zero);
            let damaged = damaged.incarnate(Identity::owner(), READ, None);
            let cost = tally(damaged.ran(), &base.world.held, &base.ever);
            for standby in [false, true] {
                let what = format!(
                    "slot {} unit {at} from {earlier}, standby {standby}",
                    named.slot
                );
                let mut world = base.world.fork();
                damage(&world.volume.1, unit, Rest::Swap(earlier));
                let identity = match standby {
                    true => Identity::standby(),
                    false => Identity::owner(),
                };
                if standby {
                    world.take_over();
                }
                let window = Defect {
                    unit: base.slot[0],
                    span: 3,
                    reads: true,
                    writes: false,
                    times: 1,
                    bad: Bad::Unreadable,
                    least: 2,
                };
                let faults = (None, Some(window));
                let start = with_reads(32, || world.incarnate_over(identity, READ, faults));
                assert_eq!(start.failed[0], 1, "premise: {what}: one failed command");
                let ran = start.ran();
                assert_eq!(tally(ran, &base.world.held, &base.ever), cost, "{what}");
                let warm = ran.warm.as_ref().expect("the load's report").warm;
                assert_eq!((warm.failed_units, warm.unread_units), (1, 0), "{what}");
            }
        }
    }
    assert!(
        met.contains(&1),
        "premise: an earlier checkpoint's data unit: {met:?}"
    );
}

struct Late {
    acknowledged: bool,
    held: bool,
    staged: NamedCheckpoint,
    parked: ShardRecord,
    landed: Vec<crate::storage::store::Outcome>,
    exit: Exit,
}

fn taken_over_ahead_of_its_publish(world: &World, removed: u8, commits: bool) -> Late {
    use super::super::capture::Pass;
    use super::super::capture_tests::{Unanswered, capturing_on};
    use crate::failover::records::Record;
    use crate::storage::page_coverage::Interval;
    use crate::storage::store::Write;
    use crate::storage::store::sim::Arm;
    let tap = Rc::new(RefCell::new(Tap::default()));
    let link: &'static Link = Box::leak(Box::default());
    let (volume, registry) = (world.volume.clone(), world.registry.clone());
    let run = |staged: Result<Stage<'_>, Shorted<'_>>| {
        let Ok(mut stage) = staged else {
            panic!("premise: the start over a damaged unit reaches Live");
        };
        let store = Unanswered::over(&stage.store, Arm::Hold);
        let (armed, shared) = (Rc::clone(&store.armed), stage.store.clone());
        let mut duties = capturing_on(&stage, store, MemLog::default());
        let (mut acknowledged, mut held_back, mut landed) = (None, true, None);
        let (mut named, mut parked) = (None, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let exit = duties.turn(owner, now);
                held_back &= owner.holds_every_fill();
                if acknowledged.is_none() {
                    let version = crate::storage::CacheVersion;
                    let interval = Interval::new(version(0), version(5)).expect("an interval");
                    let mut budget = WorkBudget::new(1 << 20);
                    let key = object_key(removed);
                    let held = owner.invalidate_interval(&key, interval, 4, &mut budget);
                    let mut client = Client::open(shared.clone(), MemLog::default()).unwrap();
                    let mut replies = Vec::new();
                    let written = owner.cover_pending(&mut client, &mut replies, now);
                    acknowledged = Some(held.is_ok() && written.is_ok() && replies.len() == 1);
                }
                let pass = &duties.capture.as_ref().expect("the capture").pass;
                if let Pass::Proving { staged, .. } = pass
                    && landed.is_none()
                {
                    named = Some(staged.named());
                    armed.set(true);
                }
                if landed.is_none() && shared.0.borrow().parked().len() == 1 {
                    parked = shared.0.borrow().parked().front().map(|(_, write)| {
                        let Write::Exact { value, .. } = write else {
                            panic!("premise: the Publish is an exact-version write");
                        };
                        ShardRecord::decode(value).expect("a write of the shard record")
                    });
                    let ahead = commits.then(|| shared.release());
                    take_over(&registry, &world.volume.1, &shared);
                    landed = Some(ahead.unwrap_or_else(|| shared.release()));
                }
                exit
            },
        );
        Late {
            acknowledged: acknowledged == Some(true),
            held: held_back,
            staged: named.expect("premise: the pass proved its cut"),
            parked: parked.expect("premise: the parked write"),
            landed: landed.expect("premise: the tenure sent its Publish"),
            exit: served.exit,
        }
    };
    let registry_of = world.registry.clone();
    tapped(&tap, || {
        inline(|| staged_unsettled_as(Identity::owner(), (volume, registry_of), link, run))
    })
}

#[test]
fn a_takeover_of_a_tenure_whose_publish_arrives_late_serves_no_row_behind_a_removal_or_a_fill() {
    use crate::storage::store::{Outcome, Refusal};
    let base = roomy(1);
    let unit = base.slot[1];
    let cost = damaged_at_rest(&base, unit);
    let (removed, filled) = (cost.lost[0], cost.lost[1]);
    let refilling = Plan {
        gets: Gets::Refill(filled, Some(removed)),
        ..READ
    };
    for commits in [false, true] {
        let what = format!("the Publish commits ahead of the fence: {commits}");
        let mut world = base.world.fork();
        let loaded = shard_record(&world.volume.0).checkpoint;
        damage(&world.volume.1, unit, Rest::Xor);
        let late = taken_over_ahead_of_its_publish(&world, removed, commits);
        damage(&world.volume.1, unit, Rest::Xor);
        assert!(
            late.acknowledged && late.held,
            "premise: {what}: the INVALIDATE is acknowledged, and the hold stands to the tenure's end"
        );
        assert_eq!(late.exit, Exit::Deposed, "{what}");
        assert_eq!(
            late.parked.checkpoint,
            Some(late.staged),
            "{what}: the write that arrives late is the Publish of the pass's own checkpoint"
        );
        assert_ne!(Some(late.staged), loaded, "premise: {what}");
        assert_eq!(late.landed.len(), 1, "{what}");
        match commits {
            false => assert_eq!(late.landed[0], Outcome::NotCommitted(Refusal::Condition)),
            true => assert!(
                matches!(late.landed[0], Outcome::Committed(_)),
                "{what}: {:?}",
                late.landed
            ),
        }
        let named = shard_record(&world.volume.0).checkpoint;
        let expected = match commits {
            false => loaded,
            true => Some(late.staged),
        };
        assert_eq!(
            named, expected,
            "{what}: a refused Publish leaves the loaded checkpoint named, and a committed one names its own"
        );
        let mut ledger = base.world.held.clone();
        ledger.remove(&removed);
        let first = world.incarnate(Identity::standby(), refilling, None);
        let ran = first.ran();
        assert_eq!(
            ran.refill,
            Some((Ok(()), true)),
            "premise: {what}: the successor fills a lost key and removes it"
        );
        assert_eq!(
            ran.early,
            [
                (removed, Ok(None)),
                (filled, Ok(Some(body(filled, u64::MAX))))
            ],
            "{what}: ahead of the removal the successor misses the invalidated key and serves the fill's bytes"
        );
        assert_eq!(
            issues(&first, unit) > 0,
            !commits,
            "{what}: the successor reads the loaded slot only where the Publish was refused"
        );
        ledger.remove(&filled);
        let next = world.incarnate(Identity::standby(), READ, None);
        assert_eq!(
            next.before.checkpoint, named,
            "{what}: the slot named at the end"
        );
        let served = match commits {
            false => whole(&ledger),
            true => Tally {
                hits: cost.hits,
                lost: (cost.lost.iter().copied())
                    .filter(|n| ledger.contains_key(n))
                    .collect(),
                ..Tally::default()
            },
        };
        assert_eq!(
            tally(next.ran(), &ledger, &base.ever),
            served,
            "{what}: the unit reads well, and no row returns behind the removals and the fill of its keys"
        );
    }
}

type Spans = Vec<(u64, u64)>;

fn slot_reads(inc: &Inc, slot: [u64; 3]) -> (Spans, Spans) {
    let of_slot = |span: &&(u64, u64)| slot.contains(&span.0);
    let spans = inc.spans.iter().filter(of_slot).copied();
    let (wide, mut alone): (Vec<_>, Vec<_>) = spans.partition(|(_, units)| *units > 1);
    alone.sort_unstable();
    (wide, alone)
}

#[test]
fn each_failed_slot_read_whose_units_read_alone_loads_whole_and_a_unit_that_fails_alone_and_then_reads_holds_on_each_host()
 {
    let _capturing = Capturing::set();
    struct Row {
        name: &'static str,
        faults: (Option<ReadFault>, Option<Defect>),
        wide: usize,
        alone: Vec<(u64, usize)>,
        ended_bad: [u64; 2],
        unread: Option<u32>,
    }
    let base = roomy(1);
    let held = base.world.held.clone();
    let [counts, lost, neighbour] = base.slot;
    let defect = |unit, span, times, least| {
        Some(Defect {
            unit,
            span,
            reads: true,
            writes: false,
            times,
            bad: Bad::Unreadable,
            least,
        })
    };
    let rows = [
        Row {
            name: "one window fails",
            faults: (None, defect(lost, 1, 1, 2)),
            wide: 1,
            alone: vec![(counts, 1), (lost, 1), (neighbour, 1)],
            ended_bad: [1, 0],
            unread: None,
        },
        Row {
            name: "every window fails",
            faults: (None, defect(counts, 3, u64::MAX, 2)),
            wide: 1,
            alone: vec![(counts, 1), (lost, 1), (neighbour, 1)],
            ended_bad: [1, 0],
            unread: None,
        },
        Row {
            name: "unit 0 fails once alone",
            faults: (None, defect(counts, 1, 2, 1)),
            wide: 1,
            alone: vec![(counts, 1)],
            ended_bad: [2, 0],
            unread: Some(3),
        },
        Row {
            name: "a data unit fails alone",
            faults: (unreadable(lost), None),
            wide: 1,
            alone: vec![(counts, 1), (lost, 1)],
            ended_bad: [0, 2],
            unread: Some(2),
        },
        Row {
            name: "a confirming read of several units fails",
            faults: (
                Form::Each(Bad::Lying, Bad::Unreadable).fault(neighbour, true),
                None,
            ),
            wide: 2,
            alone: vec![],
            ended_bad: [0, 2],
            unread: Some(3),
        },
    ];
    for row in rows {
        for standby in [false, true] {
            let what = format!("{}, standby {standby}", row.name);
            let mut world = base.world.fork();
            let identity = match standby {
                true => Identity::standby(),
                false => Identity::owner(),
            };
            if standby {
                world.take_over();
            }
            let first = with_reads(4, || world.incarnate_over(identity, READ, row.faults));
            assert_eq!([first.failed[0], first.applied], row.ended_bad, "{what}");
            let (wide, alone) = slot_reads(&first, base.slot);
            assert_eq!(wide, vec![(counts, 3); row.wide], "{what}");
            let mut expected = Vec::new();
            for &(unit, reads) in &row.alone {
                expected.extend(vec![(unit, 1); reads]);
            }
            assert_eq!(
                alone, expected,
                "{what}: each read of the slot, by unit and width"
            );
            if row.unread.is_none() {
                let ran = first.ran();
                assert_eq!(tally(ran, &held, &base.ever), whole(&held), "{what}");
                assert_eq!(first.after.checkpoint, first.before.checkpoint, "{what}");
                assert_eq!(firing(&ran.entries), NONE, "{what}");
                let warm = ran.warm.as_ref().expect("the load's report").warm;
                assert_eq!((warm.unread_units, warm.first_damage), (0, None), "{what}");
                assert_eq!(warm.failed_reads.first_units[0], Some(0), "{what}");
                assert_eq!(warm.failed_reads.count(), 1, "{what}");
            } else {
                held_and_nothing_written(&first, &what);
                let warm = refusal_of(&first).warm;
                assert_eq!(
                    (Some(warm.unread_units), warm.disputed_units),
                    (row.unread, 0),
                    "{what}"
                );
                assert!(warm.failed_reads.any, "{what}");
            }
            let next = world.incarnate(identity, READ, None);
            assert_eq!(
                tally(next.ran(), &held, &base.ever),
                whole(&held),
                "{what}: the next start reads the slot well"
            );
        }
    }
}

#[test]
fn a_unit_past_the_count_of_lost_units_is_read_once_and_holds_on_each_host() {
    let _capturing = Capturing::set();
    let base = roomy(1);
    let held = base.world.held.clone();
    let both = Defect {
        unit: base.slot[1],
        span: 2,
        reads: true,
        writes: false,
        times: u64::MAX,
        bad: Bad::Unreadable,
        least: 1,
    };
    for standby in [false, true] {
        let what = format!("standby {standby}");
        let mut world = base.world.fork();
        let identity = match standby {
            true => Identity::standby(),
            false => Identity::owner(),
        };
        if standby {
            world.take_over();
        }
        let first = with_reads(1, || {
            world.incarnate_over(identity, READ, (None, Some(both)))
        });
        held_and_nothing_written(&first, &what);
        assert_eq!(refusal_of(&first).warm.unread_units, 2, "{what}");
        let (_, alone) = slot_reads(&first, base.slot);
        let of = |unit: u64| alone.iter().filter(|read| **read == (unit, 1)).count();
        for unit in [base.slot[1], base.slot[2]] {
            assert_eq!(
                of(unit),
                1,
                "{what}: a unit whose own read failed is not read again in the start"
            );
        }
        let next = world.incarnate(identity, READ, None);
        assert_eq!(tally(next.ran(), &held, &base.ever), whole(&held), "{what}");
    }
}

#[test]
fn a_capture_start_refused_for_want_of_a_slot_while_the_replacement_is_owed_ends_the_tenure_with_a_rerun()
 {
    let base = roomy(1);
    let held = base.world.held.clone();
    let unit = base.slot[1];
    let cost = damaged_at_rest(&base, unit);
    let slots = u64::from(layout().slots);
    let owed = Plan {
        keys: WIDE,
        gets: Gets::Owed(12_000),
        ..VERIFY
    };
    let mut world = base.world.fork();
    damage(&world.volume.1, unit, Rest::Zero);
    let first = world.incarnate_over(Identity::owner(), owed, (None, Some(unit_writes_fail())));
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
    let next = world.incarnate(Identity::owner(), SETTLED, None);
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

/// A shard whose record names no checkpoint: each start of it opens cold and owes its first publication.
fn unnamed() -> World {
    World {
        volume: super::super::tests::unnamed_volume(),
        registry: own_holds(),
        held: Held::new(),
        choices: Choices::of(77),
    }
}

/// A start of [`unnamed`]'s shard on a device that fails each write of a checkpoint unit: each pass ends abandoned
/// until no slot is free, and the start of the next pass is refused.
fn refused_cold(world: &mut World) -> Inc {
    let owed = Plan {
        keys: WIDE,
        gets: Gets::Owed(12_000),
        ..Plan::of(3_000, 0)
    };
    world.incarnate_over(Identity::owner(), owed, (None, Some(unit_writes_fail())))
}

#[test]
fn three_starts_in_a_row_that_can_start_no_pass_each_page_once_behind_reports_that_read_served() {
    use crate::failover::report::alarm_tests::{catalog, row};
    use crate::failover::report::status::serves;
    use crate::failover::report::{Hold, Metadata};
    use crate::failover::serving::State;

    let mut world = unnamed();
    let named = shard_record(&world.volume.0);
    assert_eq!(named.checkpoint, None, "premise");
    let rows = catalog();
    let mut spent = Vec::new();
    for start in 1..=3 {
        let inc = refused_cold(&mut world);
        let ran = inc.ran();
        let rerun = Exit::Rerun(crate::host::Rerun::Withdrawn);
        assert_eq!(
            ran.exit, rerun,
            "start {start}: the tenure ends with a rerun"
        );
        assert_eq!(
            (ran.publications, inc.after.checkpoint, inc.after.cut),
            (0, named.checkpoint, named.cut),
            "start {start}: the record names no checkpoint behind each start"
        );
        for (at, entry) in ran.entries.iter().enumerate() {
            let state = (entry.serving, entry.withheld, entry.refusal, entry.hold);
            let admitted = (Some(State::Serving), false, None, Some(Hold::Clear));
            assert_eq!(state, admitted, "start {start}, report {at}");
            assert!(
                serves(entry) && entry.metadata == Some(Metadata::Open),
                "start {start}, report {at}: the zone's unserved clock reads this report served"
            );
            assert_eq!(
                (entry.publication_due, entry.served, entry.retention),
                (Some(true), Some(0), None),
                "start {start}, report {at}: the report holds an owed publication, no completed read and no \
                 load's account, and no field of it names what refuses the start of a pass"
            );
        }
        let last = ran.entries.last().expect("a report entry").captures;
        assert!(
            last.refused >= Some(1) && last.abandoned == Some(u64::from(layout().slots)),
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
                &[("replacement-refused", 1)][..],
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
        let inc = refused_cold(&mut unnamed());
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
    let _memory = crate::host::plan::tests::holding_mib(940);
    const S: u64 = 1_000_000;
    let end = RefusedEnd::of_the_ground_s_tenure();
    for (cycle, starts) in [(180, 200_u32), (65, 20), (70, 20), (185, 20)] {
        on_threads(5, |at| {
            for phase in [at as u64, at as u64 + 5] {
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
        });
    }
}

/// A loop out of step with the reports: 50 starts 184.2 s apart, whose seals fall inside the span behind a tenure's
/// last status at some starts and outside it at the rest. Each tenure's refused start stands in one sealed report
/// and pages once: an agent that keeps a last status that a report has carried seals it a second time.
#[test]
fn a_loop_of_refused_starts_out_of_step_with_the_reports_seals_each_tenure_s_last_status_once() {
    const S: u64 = 1_000_000;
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
