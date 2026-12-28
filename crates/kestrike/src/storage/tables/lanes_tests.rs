//! Range-split installs against the one-at-a-time install, the serial oracle of the same effects: over 1, 3, 4 and 16
//! lanes, each lane on its own thread, the tables after the lanes fold equal, word for word, the tables after the same
//! bindings install one at a time in lane order, policy order, free-set summaries and every counter included, in one
//! round and in two; and a planted lane defect breaks the equality or the lane's range.

use std::sync::atomic::Ordering;

use super::super::super::allocation::AllocationId;
use super::super::super::blocks::Block;
use super::super::super::extent::ExtentLocator;
use super::super::super::held::Held;
use super::super::super::owner::{Pool, Storage};
use super::super::super::owner_fixture::{Shape, storage_shaped_as};
use super::super::super::policy::{POLICY_NONE, PolicySlot};
use super::super::super::portable::PortableExpiry;
use super::super::super::reserve::Restored;
use super::super::super::seeded::SplitMix64;
use super::super::super::slot::Record;
use super::super::super::test_platform::TestPlatform;
use super::super::super::word::{self, INCARNATION, MARKER};
use super::super::{Naming, SlotState, Tables};
use super::{Folded, by_place, lane_len};

const SLOTS: usize = 1024;
const WRITER: u64 = (1 << 32) | 4;

/// A storage of `slots` slots.
fn storage(slots: usize) -> Storage<TestPlatform> {
    if slots == SLOTS {
        return storage_shaped_as(
            Shape {
                units: SLOTS + 64,
                slots: SLOTS,
            },
            8192,
        );
    }
    use super::super::super::publish_tests::{index_config, storage_config, storage_from};
    let mut config = storage_config(slots);
    config.volume.metadata_units = 1024;
    config.volume.raw_bytes = (slots + 1 + 1024) * super::super::super::IO_UNIT;
    let limits = [slots.min(1 << 12)];
    let index = index_config(&limits, (1, 1), 1);
    storage_from(
        &config,
        &index,
        TestPlatform::heap(super::super::super::publish_tests::PAGE),
    )
}

/// `count` bindings of distinct random slots, in random order, with random facts.
fn bindings(rng: &mut SplitMix64, count: usize, slots: usize) -> Vec<Restored> {
    let mut slots: Vec<usize> = (0..slots).collect();
    for at in (1..slots.len()).rev() {
        slots.swap(at, rng.below(at as u64 + 1) as usize);
    }
    slots[..count]
        .iter()
        .map(|&slot| {
            let mut key = [0; 32];
            for word in key.chunks_mut(8) {
                word.copy_from_slice(&rng.next_u64().to_le_bytes());
            }
            Restored {
                id: AllocationId::of_record_tag((slot as u64) << 32 | (1 + rng.below(3))),
                session: (1 << 32) | 2,
                version: rng.below(4),
                key,
                fingerprint: rng.next_u64(),
                expiry: PortableExpiry {
                    deadline_ns: 1 << 40 | rng.below(1 << 20),
                    lifetime_ms: 1 + rng.below(1000) as u32,
                },
                expires_at_s: 100 + rng.below(1 << 16) as u32,
                locator: ExtentLocator::new(slot as u64, 1).unwrap().ending_at(4096),
                tail: rng.below(4096) as u16,
            }
        })
        .collect()
}

/// The one-at-a-time install of `restored` the range-split core replaces, through the tables' single-slot paths.
fn serial(tables: &mut Tables<'_>, live: &Pool, restored: &Restored) {
    let slot = restored.id.slot_index();
    let record = &live.records()[slot];
    let free = record.ident.load(Ordering::Relaxed);
    assert!(tables.free_slots().contains(slot) && free & !INCARNATION == 0);
    let capture = live.capture_lock().unwrap();
    tables.free_slots().take(slot);
    record.set_locator(restored.locator);
    record.set_fingerprint(restored.fingerprint);
    record.set_expires_at_s(restored.expires_at_s);
    tables.tails[slot] = restored.tail;
    let naming = Naming {
        session: restored.session,
        version: restored.version,
    };
    tables.bind_naming(slot, restored.key, restored.expiry, naming);
    live.capture_insert(&capture, slot);
    if tables.state.note_deadline(restored.expires_at_s) {
        live.publish_deadline_bound(tables.state.earliest_deadline);
    }
    let installed =
        u64::from(restored.id.incarnation()) | SlotState::Resident.bits() | MARKER | word::REF;
    tables.queue().link_with(slot, |linked| {
        let exchanged = record.ident.compare_exchange(
            free,
            installed | linked,
            Ordering::Release,
            Ordering::Relaxed,
        );
        assert!(exchanged.is_ok());
    });
    tables.state.ledger.free -= 1;
    tables.state.ledger.resident += 1;
}

/// A planted lane defect.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Plant {
    None,
    /// The fold skips the summary bits of the words a lane emptied.
    NoSummaries,
    /// The fold skips the policy splice of every lane but the first.
    OneSplice,
    /// The fold skips the slot ledger.
    NoLedger,
    /// Lane `k` installs the bindings of lane `k + 1`.
    Shifted,
    /// The load's last fold receives `None` for its writer session.
    Unturned,
}

/// Installs `restored` over `lanes` lanes, one thread each, and folds them with `turn`.
fn parallel(
    tables: &mut Tables<'_>,
    live: &Pool,
    restored: &[Restored],
    lanes: usize,
    (plant, turn): (Plant, Option<u64>),
) {
    let slots = tables.records.len();
    let len = lane_len(slots, lanes);
    let count = slots.div_ceil(len);
    let mut work = vec![Vec::new(); count];
    for binding in restored {
        work[binding.id.slot_index() / len].push(*binding);
    }
    if plant == Plant::Shifted {
        work.rotate_left(1);
    }
    let reserve: Vec<u64> = work.iter().map(|lane| lane.len() as u64).collect();
    let capture = live.capture_lock().unwrap();
    let split = tables.lanes(live, &capture, len, &reserve);
    let mut folds: Vec<Folded> = std::thread::scope(|scope| {
        let workers: Vec<_> = (split.zip(&work))
            .map(|(mut lane, bindings)| {
                scope.spawn(move || {
                    for binding in bindings {
                        lane.install(binding, WRITER).unwrap();
                    }
                    lane.done()
                })
            })
            .collect();
        (workers.into_iter())
            .map(|worker| {
                worker
                    .join()
                    .unwrap_or_else(|panic| std::panic::resume_unwind(panic))
            })
            .collect()
    });
    match plant {
        Plant::NoSummaries => folds
            .iter_mut()
            .for_each(|fold| fold.emptied = (None, Vec::new())),
        Plant::OneSplice => folds.iter_mut().skip(1).for_each(|fold| fold.installed = 0),
        _ => {}
    }
    let ledger = tables.state.ledger;
    if tables.fold_lanes(live, &capture, folds, turn) {
        live.publish_deadline_bound(tables.state.earliest_deadline);
    }
    if plant == Plant::NoLedger {
        tables.state.ledger = ledger;
    }
}

/// Every word the install writes, in one vector per table, slot order.
fn snapshot(storage: &Storage<TestPlatform>) -> Vec<Vec<u64>> {
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let tables = access.tables();
    let records = live.records();
    let atomics = |words: &[std::sync::atomic::AtomicU64]| {
        words
            .iter()
            .map(|word| word.load(Ordering::Relaxed))
            .collect()
    };
    let shot = vec![
        records
            .iter()
            .map(|record| record.ident.load(Ordering::Relaxed))
            .collect(),
        records
            .iter()
            .map(|record| record.locator().bits())
            .collect(),
        records.iter().map(|record| record.fingerprint()).collect(),
        records
            .iter()
            .map(|record| u64::from(record.expires_at_s()))
            .collect(),
        records
            .iter()
            .map(|record| u64::from(record.prev()))
            .collect(),
        tables
            .policy_next
            .iter()
            .map(|&next| u64::from(next))
            .collect(),
        tables.free_slots.to_vec(),
        tables.tails.iter().map(|&tail| u64::from(tail)).collect(),
        tables
            .keys
            .iter()
            .flat_map(|key| key.chunks(8))
            .map(|word| u64::from_le_bytes(word.try_into().unwrap()))
            .collect(),
        tables.deadlines.to_vec(),
        tables
            .lifetimes
            .iter()
            .map(|&lifetime| u64::from(lifetime))
            .collect(),
        atomics(tables.generations),
        atomics(tables.versions),
        atomics(tables.steps),
        vec![
            u64::from(tables.domain.head),
            u64::from(tables.domain.tail),
            u64::from(tables.domain.members),
            tables.state.ledger.free as u64,
            tables.state.ledger.resident as u64,
            u64::from(tables.state.earliest_deadline),
            u64::from(tables.state.pass_earliest),
            live.insert_step.load(Ordering::Relaxed),
            live.eligible.load(Ordering::Relaxed) as u64,
            u64::from(live.deadline_bound.load(Ordering::Relaxed)),
        ],
    ];
    access.release();
    shot
}

/// The tables after `restored` installs over `lanes` lanes under `plant`, and after the one-at-a-time install in lane
/// order.
fn both(
    slots: usize,
    restored: &[Restored],
    lanes: usize,
    plant: Plant,
) -> (Vec<Vec<u64>>, Vec<Vec<u64>>) {
    rounds(slots, &[restored], lanes, plant, false)
}

/// [`both`] over consecutive install rounds on the same tables, each round folded before the next; the one-at-a-time
/// install takes each round's bindings in lane order. With `turned`, the last round's fold receives [`WRITER`]
/// unless `plant` is [`Plant::Unturned`], and [`turn`] rotates the one-at-a-time install's list to [`tail_of`]
/// every bound slot.
fn rounds(
    slots: usize,
    rounds: &[&[Restored]],
    lanes: usize,
    plant: Plant,
    turned: bool,
) -> (Vec<Vec<u64>>, Vec<Vec<u64>>) {
    let (split, one) = (storage(slots), storage(slots));
    for (storage, parallel_install) in [(&split, true), (&one, false)] {
        let live = storage.live_pool().unwrap();
        let mut bound: Vec<usize> = Vec::new();
        for (round, restored) in rounds.iter().enumerate() {
            let last = turned && round + 1 == rounds.len();
            let mut access = live.lock().unwrap();
            let mut tables = access.tables();
            if parallel_install {
                let session = (last && plant != Plant::Unturned).then_some(WRITER);
                parallel(&mut tables, live, restored, lanes, (plant, session));
            } else {
                let len = lane_len(slots, lanes);
                let mut ordered = restored.to_vec();
                ordered.sort_by_key(|binding| binding.id.slot_index() / len);
                for binding in &ordered {
                    serial(&mut tables, live, binding);
                }
                bound.extend(ordered.iter().map(|binding| binding.id.slot_index()));
                if last {
                    turn(&mut tables, live, tail_of(&bound, slots));
                }
            }
            access.release();
        }
    }
    (snapshot(&split), snapshot(&one))
}

/// Over 1, 3, 4 and 16 lanes and seeded binding sets of up to every slot, on 1,024 slots, where 3 lanes of 384 slots
/// need the 64-slot alignment, and on 5,000 slots, whose free set has three levels, the lanes' tables equal the
/// one-at-a-time install's in lane order: record words, locators, fingerprints, deadlines, policy links and domain,
/// every free-set word of every level, tails, keys, portable pairs, generations, versions, insertion steps, the slot
/// ledger, both deadline bounds, the insertion clock and the membership count.
#[test]
fn a_range_split_install_equals_the_one_at_a_time_install_in_lane_order() {
    let mut rng = SplitMix64::new(0x1446a);
    for (slots, cases) in [(SLOTS, 20), (5000, 8)] {
        for case in 0..cases {
            let count = [1, 64, 300, slots][case % 4];
            let restored = bindings(&mut rng, count, slots);
            for lanes in [1, 3, 4, 16] {
                let (split, one) = both(slots, &restored, lanes, Plant::None);
                assert_eq!(split, one, "{slots} slots case {case}, {lanes} lanes");
            }
        }
    }
}

/// Controls: a fold that skips the emptied words' summary bits, one that splices only the first lane's policy
/// sublist, and one that skips the slot ledger each leave tables the one-at-a-time install does not.
#[test]
fn a_fold_that_skips_summaries_a_splice_or_the_ledger_differs_from_the_one_at_a_time_install() {
    let restored = bindings(&mut SplitMix64::new(7), SLOTS, SLOTS);
    for plant in [Plant::NoSummaries, Plant::OneSplice, Plant::NoLedger] {
        let (split, one) = both(SLOTS, &restored, 4, plant);
        assert_ne!(split, one, "control {plant:?}");
        if plant == Plant::OneSplice {
            // The policy links and the domain's head and tail differ, not the counters alone.
            let policy = |shot: &[Vec<u64>]| {
                (
                    shot[4].clone(),
                    shot[5].clone(),
                    shot.last().unwrap()[..2].to_vec(),
                )
            };
            assert_ne!(policy(&split), policy(&one), "control {plant:?}");
        }
    }
}

/// Two install rounds on the same tables, the second over the first's folded state, equal the one-at-a-time install of
/// each round in lane order, so a fold composes with the policy list, free set and counters an earlier fold left.
#[test]
fn a_second_range_split_round_over_folded_tables_equals_the_one_at_a_time_install() {
    let mut rng = SplitMix64::new(0x1446b);
    for lanes in [1, 3, 4, 16] {
        let restored = bindings(&mut rng, 600, SLOTS);
        let (first, second) = restored.split_at(250);
        let (split, one) = rounds(SLOTS, &[first, second], lanes, Plant::None, false);
        assert_eq!(split, one, "{lanes} lanes");
    }
}

/// When the second round's fold receives the writer session, the tables equal the one-at-a-time install of both
/// rounds rotated once to [`tail_of`] every bound slot: the last fold's rotation covers the members an earlier fold
/// linked.
#[test]
fn a_load_s_last_fold_rotates_the_list_every_fold_of_the_load_built() {
    let mut rng = SplitMix64::new(0x1446c);
    for (slots, count) in [(SLOTS, 600), (5000, 1500)] {
        for lanes in [1, 3, 4, 16] {
            let restored = bindings(&mut rng, count, slots);
            let (first, second) = restored.split_at(count / 3);
            let (split, one) = rounds(slots, &[first, second], lanes, Plant::None, true);
            assert_eq!(split, one, "{slots} slots, {lanes} lanes");
        }
    }
}

/// Control: a last fold that receives `None` keeps the lanes' order, so its two link tables and the domain's ends
/// differ from the rotated one-at-a-time install's and every other word is equal.
#[test]
fn a_last_fold_given_no_session_keeps_the_lanes_order_and_differs_from_the_rotated_install() {
    let restored = bindings(&mut SplitMix64::new(0x1446c), 600, SLOTS);
    let (first, second) = restored.split_at(200);
    let (split, one) = rounds(SLOTS, &[first, second], 4, Plant::Unturned, true);
    let differing: Vec<usize> = (0..split.len())
        .filter(|&table| split[table] != one[table])
        .collect();
    assert_eq!(
        differing,
        [4, 5, split.len() - 1],
        "control: the lanes' order"
    );
    let counters = |shot: &[Vec<u64>]| shot.last().unwrap()[2..].to_vec();
    assert_eq!(counters(&split), counters(&one), "control: the counters");
}

/// Control: a lane handed another lane's bindings refuses the first of them by panic before any write.
#[test]
#[should_panic(expected = "a restored binding outside its lane")]
fn a_lane_given_another_lanes_binding_panics_before_it_writes() {
    let restored = bindings(&mut SplitMix64::new(9), 64, SLOTS);
    let _ = both(SLOTS, &restored, 4, Plant::Shifted);
}

/// Control: a lane length off the 64-slot alignment refuses the split by panic before any lane exists.
#[test]
#[should_panic(expected = "a lane boundary off the 64-slot alignment")]
fn a_misaligned_lane_length_refuses_the_split() {
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let capture = live.capture_lock().unwrap();
    let _ = tables.lanes(live, &capture, 72, &[0, 0]).count();
}

/// [`WRITER`] draws slot 992 of 1,024 slots and slot 4,846 of 5,000. The fold's tail is the least slot of `bound`
/// at or above the draw, else the least slot of `bound`.
fn tail_of(bound: &[usize], slots: usize) -> usize {
    let drawn = match slots {
        1024 => 992,
        5000 => 4846,
        other => panic!("no worked start for {other} slots"),
    };
    let above = bound.iter().copied().filter(|&slot| slot >= drawn).min();
    (above.or(bound.iter().copied().min())).expect("a bound slot")
}

/// The rotation preserves the members' cyclic order and places `member` at the tail.
fn turn(tables: &mut Tables<'_>, live: &Pool, member: usize) {
    let mut members = tables.queue().members();
    let at = members.iter().position(|&slot| slot == member);
    members.rotate_left(at.expect("a member") + 1);
    let records = live.records();
    for (at, &slot) in members.iter().enumerate() {
        let newer = match at {
            0 => POLICY_NONE,
            _ => members[at - 1] as u32,
        };
        records[slot].set_prev(newer);
        tables.policy_next[slot] = members
            .get(at + 1)
            .map_or(POLICY_NONE, |&older| older as u32);
    }
    tables.domain.head = members[0] as u32;
    tables.domain.tail = members[members.len() - 1] as u32;
}

/// The slot the selection examines first and the list's head after one lane installs the bindings of `slots` in
/// slot order for writer session `writer` and folds.
fn ends(slots: &[usize], writer: u64) -> (u32, u32) {
    let mut restored = bindings(&mut SplitMix64::new(11), SLOTS, SLOTS);
    restored.retain(|binding| slots.contains(&binding.id.slot_index()));
    restored.sort_by_key(|binding| binding.id.slot_index());
    assert_eq!(
        restored.len(),
        slots.len(),
        "every named slot holds a binding"
    );
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    let capture = live.capture_lock().unwrap();
    let reserve = [restored.len() as u64];
    let mut lane = (tables.lanes(live, &capture, SLOTS, &reserve).next()).expect("one lane");
    for binding in &restored {
        lane.install(binding, writer).unwrap();
    }
    let fold = lane.done();
    tables.fold_lanes(live, &capture, [fold], Some(writer));
    drop(capture);
    let ends = (tables.queue().start(), tables.domain.head);
    access.release();
    ends
}

#[test]
fn a_fold_turns_the_list_to_the_tail_its_writer_session_draws() {
    let every: Vec<usize> = (0..SLOTS).collect();
    let starts = [992, 210, 452, 693, 935, 153, 395, 636];
    let of_two = [100, 600, 600, 100, 100, 600, 600, 100];
    for (at, (full, two)) in starts.into_iter().zip(of_two).enumerate() {
        let writer = WRITER + 2 * at as u64;
        assert_eq!(
            ends(&every, writer),
            (full, full - 1),
            "session {writer:#x}, every slot bound"
        );
        assert_eq!(
            ends(&[100, 600], writer),
            (two, 700 - two),
            "session {writer:#x}, two slots bound"
        );
    }
}

#[test]
fn a_fold_raises_the_kept_run_to_the_longest_extent_its_lanes_installed() {
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut restored = bindings(&mut SplitMix64::new(5), 6, SLOTS);
    let folds = [(&[2_u32, 5, 3][..], 5), (&[4, 1][..], 5), (&[7][..], 7)];
    assert_eq!(live.telemetry().kept_run(), 0, "new tables keep no run");
    for (units, kept) in folds {
        let round: Vec<Restored> = restored.drain(..units.len()).collect();
        let sized: Vec<Restored> = (round.iter().zip(units))
            .map(|(binding, &units)| Restored {
                locator: ExtentLocator::new(binding.id.slot_index() as u64, units).unwrap(),
                ..*binding
            })
            .collect();
        let mut access = live.lock().unwrap();
        parallel(&mut access.tables(), live, &sized, 4, (Plant::None, None));
        access.release();
        assert_eq!(
            live.telemetry().kept_run(),
            kept,
            "a fold of extents of {units:?} units"
        );
    }
}

#[test]
fn a_fold_behind_a_build_of_the_lists_by_place_starts_the_build_again() {
    use super::super::super::place::PlaceLists;
    let mut restored = bindings(&mut SplitMix64::new(11), 300, SLOTS);
    restored.sort_by_key(|binding| binding.id.slot_index());
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let mut tables = access.tables();
    assert_eq!(live.place.build(live.records(), SLOTS), Some(SLOTS));
    assert!(
        live.place.built() && live.place.listed().is_empty(),
        "premise: the lists stand built over tables that hold no binding"
    );
    let capture = live.capture_lock().unwrap();
    let reserve = [restored.len() as u64];
    let mut lane = (tables.lanes(live, &capture, SLOTS, &reserve).next()).expect("one lane");
    for binding in &restored {
        lane.install(binding, WRITER).unwrap();
    }
    let fold = lane.done();
    tables.fold_lanes(live, &capture, [fold], Some(WRITER));
    drop(capture);
    assert_eq!(live.place.cursor(), 0, "the fold starts the build again");
    assert_eq!(live.place.build(live.records(), SLOTS), Some(SLOTS));
    let listed = live.place.listed();
    assert_eq!(listed, PlaceLists::scanned(live.records(), SLOTS));
    let slots: usize = listed.iter().map(|(_, slots)| slots.len()).sum();
    assert_eq!(slots, 300, "the next build lists every installed binding");
    access.release();
}

/// Slot records over `slots` slots with one policy-linked slot, drawn at random, for each of `sequences`
/// sequence handles and each first unit of `starts`, whose slot holds an extent of 1 to 64 units from there.
/// Returns the records, each extent's first unit with its slot, and the sequences' slots.
fn linked_records(
    rng: &mut SplitMix64,
    slots: usize,
    starts: &[u64],
    sequences: usize,
) -> (Vec<Record>, Vec<(u64, u32)>, Vec<u32>) {
    let records: Vec<Record> = (0..slots).map(|_| Record::free()).collect();
    let mut drawn: Vec<u32> = (0..slots as u32).collect();
    for at in (1..slots).rev() {
        drawn.swap(at, rng.below(at as u64 + 1) as usize);
    }
    let (held, extents) = drawn[..sequences + starts.len()].split_at(sequences);
    let mut link = |slot: u32, locator: ExtentLocator| {
        let record = &records[slot as usize];
        record.set_locator(locator);
        let word = SlotState::Resident.bits() | word::LINKED | (1 + rng.below(3));
        record.ident.store(word, Ordering::Relaxed);
    };
    for (block, &slot) in held.iter().enumerate() {
        let handle = Held::Sequence {
            block: Block(block as u32),
            count: 2,
        };
        link(slot, handle.locator());
    }
    for (&start, &slot) in starts.iter().zip(extents) {
        link(
            slot,
            ExtentLocator::new(start, 1 + (start % 64) as u32).unwrap(),
        );
    }
    let placed = starts
        .iter()
        .copied()
        .zip(extents.iter().copied())
        .collect();
    let held = held.to_vec();
    (records, placed, held)
}

/// `count` distinct first units below `below`, in drawn order.
fn first_units(rng: &mut SplitMix64, count: usize, below: u64) -> Vec<u64> {
    let mut seen = std::collections::BTreeSet::new();
    let mut units = Vec::with_capacity(count);
    while units.len() < count {
        let unit = rng.below(below);
        if seen.insert(unit) {
            units.push(unit);
        }
    }
    units
}

/// The relink's order is the order of one sort of the linked slots by first unit, with the sequences behind
/// every extent, whatever the buckets' span: a span of one unit and of `2^32`, a load of fewer members than a
/// bucket aims at, members that all start in one bucket, and first units past the payload units the buckets
/// are sized from. The expected order is sorted from the first units the case drew, not read back from the
/// records.
#[test]
fn the_relink_orders_the_linked_slots_as_one_sort_by_first_unit_with_the_sequences_last() {
    const TOP: u64 = 1 << 37;
    // Slots, extents, sequences, the bound of the first units and the payload units.
    let shapes: [(usize, usize, usize, u64, u64); 9] = [
        (4096, 3000, 0, 3500, 3500),
        (5000, 4000, 0, 40_000, 40_000),
        (3000, 1963, 37, 100_000, 100_000),
        (2000, 9, 0, TOP, TOP),
        (2000, 3, 2, 8192, 8192),
        (64, 1, 49, 8192, 8192),
        (4096, 3000, 5, 4000, TOP),
        (4096, 3000, 5, 100_000, 100),
        (4096, 2, 0, TOP, 1),
    ];
    for (shape, &(slots, extents, sequences, below, units)) in shapes.iter().enumerate() {
        for seed in 1..=3 {
            let mut rng = SplitMix64::new(seed * 256 + shape as u64);
            let starts = first_units(&mut rng, extents, below);
            let (records, mut placed, mut held) =
                linked_records(&mut rng, slots, &starts, sequences);
            let ordered = by_place(&records, units, (extents + sequences) as u32);
            placed.sort_unstable();
            let expected: Vec<u32> = placed.iter().map(|&(_, slot)| slot).collect();
            let (front, back) = ordered.split_at(extents);
            assert_eq!(
                front, expected,
                "shape {shape} seed {seed}: the extents by first unit"
            );
            let mut back = back.to_vec();
            back.sort_unstable();
            held.sort_unstable();
            assert_eq!(
                back, held,
                "shape {shape} seed {seed}: the sequences behind them"
            );
        }
    }
}
