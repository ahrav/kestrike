//! Range-split installs against the one-at-a-time install, the serial oracle of the same effects: over 1, 3, 4 and 16
//! lanes, each lane on its own thread, the tables after the lanes fold equal, word for word, the tables after the same
//! bindings install one at a time in lane order, policy order, free-set summaries and every counter included, in one
//! round and in two; and a planted lane defect breaks the equality or the lane's range.

use std::sync::atomic::Ordering;

use super::super::super::allocation::AllocationId;
use super::super::super::extent::ExtentLocator;
use super::super::super::owner::{Pool, Storage};
use super::super::super::owner_fixture::{Shape, storage_shaped_as};
use super::super::super::policy::{POLICY_NONE, PolicySlot};
use super::super::super::portable::PortableExpiry;
use super::super::super::reserve::Restored;
use super::super::super::seeded::SplitMix64;
use super::super::super::test_platform::TestPlatform;
use super::super::super::word::{self, INCARNATION, MARKER, VISITED};
use super::super::{Naming, SlotState, Tables};
use super::{Ages, Folded, Turn, lane_len};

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
                visited: false,
                class: rng.below(128) as u8,
            }
        })
        .collect()
}

/// The one-at-a-time install of `restored` the range-split core replaces, through the tables' single-slot paths.
fn serial(tables: &mut Tables<'_>, live: &Pool, restored: &Restored, (base, width): (u64, u64)) {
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
    let step = base + 1 + u64::from(restored.class) * width;
    live.steps()[slot].store(step, Ordering::Relaxed);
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
    (plant, turn, ages): (Plant, Option<Turn>, Ages),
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
    let split = tables.lanes(live, &capture, len, (&reserve, ages));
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
            u64::from(tables.domain.hand),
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
/// unless `plant` is [`Plant::Unturned`].
fn rounds(
    slots: usize,
    rounds: &[&[Restored]],
    lanes: usize,
    plant: Plant,
    turned: bool,
) -> (Vec<Vec<u64>>, Vec<Vec<u64>>) {
    let (split, one) = (storage(slots), storage(slots));
    let members: usize = rounds.iter().map(|round| round.len()).sum();
    let width = (members as u64).div_ceil(128).max(1);
    let ages = Ages::over(0, members as u64).expect("the clock holds the load");
    for (storage, parallel_install) in [(&split, true), (&one, false)] {
        let live = storage.live_pool().unwrap();
        let mut bound: Vec<usize> = Vec::new();
        for (round, restored) in rounds.iter().enumerate() {
            let last = turned && round + 1 == rounds.len();
            let mut access = live.lock().unwrap();
            let mut tables = access.tables();
            if parallel_install {
                let session = (last && plant != Plant::Unturned).then_some(Turn {
                    writer: WRITER,
                    hand: None,
                    ages,
                });
                parallel(&mut tables, live, restored, lanes, (plant, session, ages));
            } else {
                let len = lane_len(slots, lanes);
                let mut ordered = restored.to_vec();
                ordered.sort_by_key(|binding| binding.id.slot_index() / len);
                let before = live.insert_step.load(Ordering::Relaxed);
                for binding in &ordered {
                    serial(&mut tables, live, binding, (0, width));
                }
                let given = ordered
                    .iter()
                    .map(|binding| 1 + u64::from(binding.class) * width);
                let clock = given.fold(before, u64::max);
                live.insert_step.store(clock, Ordering::Relaxed);
                bound.extend(ordered.iter().map(|binding| binding.id.slot_index()));
                if last {
                    turn(&mut tables, live, hand_of(&bound, slots));
                    live.insert_step
                        .store(clock.max(128 * width), Ordering::Relaxed);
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

/// With the writer session, the second fold matches a one-at-a-time install that links members from both rounds in
/// cyclic slot order, starting at the slot selected by [`tail_of`].
#[test]
fn a_load_s_last_fold_links_by_class_every_member_the_load_s_folds_built() {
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

#[test]
fn a_last_fold_given_no_session_keeps_the_lanes_order_and_differs_from_the_install_linked_by_class()
{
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
    let counters = |shot: &[Vec<u64>]| {
        let last = shot.last().unwrap();
        [&last[2..3], &last[4..8], &last[9..]].concat()
    };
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
    let ages = Ages::over(0, 0).expect("the clock holds one class span");
    let _ = tables.lanes(live, &capture, 72, (&[0, 0], ages)).count();
}

/// [`WRITER`] draws slot 992 of 1,024 slots and slot 4,846 of 5,000. The fold's tail is the least slot of `bound`
/// at or above the draw, else the least slot of `bound`.
fn hand_of(bound: &[usize], slots: usize) -> usize {
    let drawn = match slots {
        1024 => 992,
        5000 => 4846,
        other => panic!("no worked start for {other} slots"),
    };
    let above = bound.iter().copied().filter(|&slot| slot >= drawn).min();
    (above.or(bound.iter().copied().min())).expect("a bound slot")
}

/// `turn` orders the members by ascending slot from `member`, the tail, wrapping to the lowest slot.
fn turn(tables: &mut Tables<'_>, live: &Pool, member: usize) {
    let mut members = tables.queue().members();
    let step = |slot: &usize| live.steps()[*slot].load(Ordering::Relaxed);
    members.sort_unstable_by_key(|slot| std::cmp::Reverse((step(slot), *slot)));
    assert!(members.contains(&member), "the hand names a member");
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
    tables.domain.hand = member as u32;
}

struct Linked {
    /// The members from the tail to the head.
    order: Vec<usize>,
    /// The slots whose word has `VISITED` set.
    marks: Vec<usize>,
    hand: u32,
    /// Each member's insertion step, in the order of `order`.
    steps: Vec<u64>,
    clock: u64,
}

fn folded(slots: &[usize], (classes, marked): (&[u8], &[usize]), hand: Option<u32>) -> Linked {
    let mut restored = bindings(&mut SplitMix64::new(11), SLOTS, SLOTS);
    restored.retain(|binding| slots.contains(&binding.id.slot_index()));
    restored.sort_by_key(|binding| std::cmp::Reverse(binding.id.slot_index()));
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
    let ages = Ages::over(0, restored.len() as u64).expect("the clock holds the load");
    let turn = Turn {
        writer: WRITER,
        hand,
        ages,
    };
    let mut lane =
        (tables.lanes(live, &capture, SLOTS, (&reserve, ages)).next()).expect("one lane");
    for binding in &restored {
        let slot = binding.id.slot_index();
        let at = slots.iter().position(|&named| named == slot);
        let binding = Restored {
            visited: marked.contains(&slot),
            class: classes[at.expect("a named slot")],
            ..*binding
        };
        lane.install(&binding, turn.writer).unwrap();
    }
    let fold = lane.done();
    tables.fold_lanes(live, &capture, [fold], Some(turn));
    drop(capture);
    assert!(!tables.domain.swept, "a load's hand is no selection's");
    assert_eq!(tables.queue().start(), tables.domain.hand);
    let mut order = tables.queue().members();
    order.reverse();
    let visited = |&slot: &usize| word::checked(live.records()[slot].word()) & VISITED != 0;
    let linked = Linked {
        marks: (0..SLOTS).filter(visited).collect(),
        hand: tables.domain.hand,
        steps: order.iter().map(|&slot| tables.step(slot)).collect(),
        clock: live.insert_step.load(Ordering::Relaxed),
        order,
    };
    access.release();
    linked
}

/// The domain's tail, head and hand behind a load of `slots` in one class under writer session `session`.
fn ends(slots: &[usize], session: u64) -> (u32, u32, u32) {
    let mut restored = bindings(&mut SplitMix64::new(11), SLOTS, SLOTS);
    restored.retain(|binding| slots.contains(&binding.id.slot_index()));
    let plain: Vec<Restored> = (restored.iter())
        .map(|binding| Restored {
            class: 0,
            ..*binding
        })
        .collect();
    let storage = storage(SLOTS);
    let live = storage.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    let ages = Ages::over(0, plain.len() as u64).expect("the clock holds the load");
    let turn = Turn {
        writer: session,
        hand: None,
        ages,
    };
    let mut tables = access.tables();
    parallel(
        &mut tables,
        live,
        &plain,
        4,
        (Plant::None, Some(turn), ages),
    );
    let ends = (tables.domain.tail, tables.domain.head, tables.domain.hand);
    access.release();
    ends
}

#[test]
fn a_fold_puts_the_hand_on_the_member_its_writer_session_draws() {
    let every: Vec<usize> = (0..SLOTS).collect();
    let starts = [992, 210, 452, 693, 935, 153, 395, 636];
    let of_two = [100, 600, 600, 100, 100, 600, 600, 100];
    for (at, (full, two)) in starts.into_iter().zip(of_two).enumerate() {
        let writer = WRITER + 2 * at as u64;
        assert_eq!(
            ends(&every, writer),
            (0, 1023, full),
            "session {writer:#x}, every slot bound"
        );
        assert_eq!(
            ends(&[100, 600], writer),
            (100, 600, two),
            "session {writer:#x}, two slots bound"
        );
    }
}

/// [`WRITER`] draws slot 992, so a fold that receives no hand starts at slot 1,000.
#[test]
fn a_fold_links_one_class_by_slot_and_puts_the_hand_at_or_above_the_slot_its_checkpoint_gave() {
    let bound = [40, 100, 600, 1000];
    let one = (&[0_u8; 4][..], &[][..]);
    let linked = folded(&bound, one, None);
    assert_eq!((linked.order, linked.hand), (bound.to_vec(), 1000));
    for (hand, at) in [
        (600, 600),
        (601, 1000),
        (101, 600),
        (0, 40),
        (1001, 40),
        (1024, 40),
        (u32::MAX, 40),
    ] {
        let linked = folded(&bound, one, Some(hand));
        assert_eq!(
            (linked.order, linked.hand),
            (bound.to_vec(), at),
            "a hand at slot {hand}"
        );
    }
}

#[test]
fn a_fold_links_the_members_by_age_class_and_by_slot_inside_a_class() {
    let bound = [40, 100, 600, 1000, 7, 300];
    let classes = [5, 0, 5, 127, 0, 64];
    let linked = folded(&bound, (&classes, &[]), Some(600));
    assert_eq!(linked.order, [7, 100, 40, 600, 300, 1000]);
    assert_eq!(linked.steps, [1, 1, 6, 6, 65, 128]);
    assert_eq!((linked.hand, linked.clock), (600, 128));
    let drawn = folded(&bound, (&classes, &[]), None);
    assert_eq!(drawn.order, [7, 100, 40, 600, 300, 1000]);
    assert_eq!(drawn.hand, 1000, "the session draws slot 992");
    let past = folded(&bound, (&classes, &[]), Some(1001));
    assert_eq!(past.hand, 7, "a hand past every member wraps to the lowest");
}

#[test]
fn a_load_of_300_members_spaces_its_classes_three_steps_apart() {
    let bound: Vec<usize> = (0..300).map(|at| at * 3).collect();
    let classes: Vec<u8> = (0..300).map(|at| (299 - at) as u8 % 128).collect();
    let linked = folded(&bound, (&classes, &[]), Some(0));
    let class_of = |slot: usize| u64::from((299 - slot / 3) as u8 % 128);
    let mut by_class = bound.clone();
    by_class.sort_by_key(|&slot| (class_of(slot), slot));
    assert_eq!(linked.order, by_class);
    let steps: Vec<u64> = (by_class.iter())
        .map(|&slot| 1 + 3 * class_of(slot))
        .collect();
    assert_eq!(linked.steps, steps);
    assert_eq!((linked.steps[299], linked.clock), (382, 384));
}

#[test]
fn an_install_sets_a_binding_s_read_mark_from_its_restored_bit_and_the_fold_keeps_it() {
    let bound = [40, 100, 600, 1000];
    let classes = [0_u8; 4];
    let linked = folded(&bound, (&classes, &[100, 1000]), Some(600));
    assert_eq!(
        (linked.order, linked.marks, linked.hand),
        (bound.to_vec(), vec![100, 1000], 600)
    );
    let unmarked = folded(&bound, (&classes, &[]), Some(600));
    assert_eq!(unmarked.marks, [0_usize; 0]);
    assert_eq!(
        folded(&bound, (&classes, &[40, 600]), None).marks,
        [40, 600]
    );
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
        let clock = live.insert_step.load(Ordering::Relaxed);
        let ages = Ages::over(clock, sized.len() as u64).expect("the clock holds the round");
        parallel(
            &mut access.tables(),
            live,
            &sized,
            4,
            (Plant::None, None, ages),
        );
        access.release();
        assert_eq!(
            live.telemetry().kept_run(),
            kept,
            "a fold of extents of {units:?} units"
        );
    }
}
