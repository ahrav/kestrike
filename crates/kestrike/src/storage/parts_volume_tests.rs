//! These tests cover a storage whose configuration asks for eight payload parts.
//!
//! A payload of 48 GiB behind the fixture's prefix of 16 units takes eight parts: a share is 6 GiB, three periods of 2 GiB, the stride is one step of 256 MiB more, and part `b` starts at `b` strides less 16 units. Parts 0 to 6 hold 1,638,384 and six times 1,638,400 units, and part 7 the remaining 1,114,128.

use std::sync::atomic::Ordering;

use super::attempt_tests::service;
use super::budget::WorkBudget;
use super::config::{ConfigError, StorageConfig};
use super::evict_tests::generous;
use super::held::Held;
use super::layout::{IO_UNIT, record_len};
use super::owner::Storage;
use super::owner_fixture::{held_units, largest_charge};
use super::portable::PortableExpiry;
use super::publication_tests::reserved;
use super::publish::PublishError;
use super::publish::{Pair, publish_restored};
use super::publish_tests::{PAGE, TRIES, index_config, storage_config, storage_from};
use super::reserve::Restored;
use super::tables::SlotIndex;
use super::test_platform::TestPlatform;
use super::word::{self, SlotState};
use super::{AllocationId, FillFailure, ReturnOutcome};
use crate::index::{IndexConfig, Key};

const UNITS: usize = 12_582_912;
/// Units from one part's begin to the next: a share of 6 GiB and one step of 256 MiB.
const STRIDE: u64 = 1_638_400;
const SLOTS: usize = 1024;
const BODY: usize = 239_000;
const RESTORED_SESSION: u64 = (1 << 32) | 2;
const WRITER: u64 = (1 << 32) | 4;

fn config(units: usize, parts: u32) -> StorageConfig {
    config_of(units, parts, SLOTS)
}

fn config_of(units: usize, parts: u32, slots: usize) -> StorageConfig {
    let mut config = StorageConfig {
        body_cap: BODY,
        lease_limit: 4 * SLOTS,
        engine_budget: 1 << 28,
        ..storage_config(slots)
    };
    config.volume = crate::storage::test_volume(units * IO_UNIT, slots);
    assert_eq!(largest_charge(&config), 59, "premise: the largest record");
    config.volume.payload_parts = parts;
    config
}

fn storage(units: usize, parts: u32) -> Storage<TestPlatform> {
    storage_of(units, parts, SLOTS)
}

fn storage_of(units: usize, parts: u32, slots: usize) -> Storage<TestPlatform> {
    let (limits, fills) = ([slots], [2usize]);
    let index = IndexConfig {
        fills: &fills,
        ..index_config(&limits, (1, 1), 1)
    };
    let storage = storage_from(
        &config_of(units, parts, slots),
        &index,
        TestPlatform::heap(PAGE),
    );
    storage.platform.ticks(&[Some(1)]);
    storage
}

fn key(n: u32) -> Key {
    let mut key = [0; 32];
    key[..4].copy_from_slice(&n.to_le_bytes());
    key
}

fn part_of(storage: &Storage<TestPlatform>, unit: u64) -> (u64, u64) {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let part = access.tables().extents().part_of(unit);
    access.release();
    part
}

/// The allocator's maximal free runs in address order, each its first unit and its length.
fn free_set(storage: &Storage<TestPlatform>) -> Vec<(u64, u64)> {
    let pool = storage.live_pool().expect("a live storage");
    let mut access = pool.lock().expect("the pool gate");
    let free = access.tables().extents().free_set();
    access.release();
    free
}

fn apart((start, len): (u64, u32), held: &[(u64, u32)]) -> bool {
    (held.iter()).all(|&(at, n)| start + u64::from(len) <= at || at + u64::from(n) <= start)
}

/// The first units of the fixture's eight parts.
fn begins() -> Vec<u64> {
    (0..8u64)
        .map(|part| (part * STRIDE).saturating_sub(16))
        .collect()
}

struct Rule {
    runs: Vec<(u64, u64, u64)>,
}

impl Rule {
    fn new() -> Self {
        let begins = begins();
        let ends = begins.iter().skip(1).chain([&(UNITS as u64)]);
        let even = 8 * STRIDE - 16;
        let runs = (begins.iter().zip(ends)).map(|(begin, end)| {
            let counted = if *end == UNITS as u64 { even } else { *end } - begin;
            (counted, end - begin, *begin)
        });
        Self {
            runs: runs.collect(),
        }
    }

    /// The part the next record takes.
    fn next(&mut self) -> usize {
        let longest = *self.runs.iter().max().expect("a part");
        let part = (self.runs.iter()).position(|run| *run == longest).unwrap();
        self.runs[part] = (longest.0 - 59, longest.1 - 59, longest.2 + 59);
        part
    }
}

/// `fill` returns the published record's `AllocationId` and the zero-based part index of its first unit.
fn fill(storage: &Storage<TestPlatform>, number: u32) -> (AllocationId, usize) {
    let mut reservation = storage
        .reserve(Some(4), Some(BODY), &mut generous())
        .expect("premise: the reservation");
    let (start, units) = held_units(storage, reservation.id());
    assert_eq!(units, 59, "premise: the record's units");
    reservation.mark_written();
    let completed = reservation.complete(key(number), u64::MAX, &mut generous());
    let Ok(completed) = completed else {
        panic!("premise: the completion");
    };
    let id = completed
        .publish(TRIES, &mut generous())
        .expect("premise: the publication");
    let part = begins().iter().rposition(|&begin| begin <= start);
    (id, part.expect("unit 0 begins a part"))
}

/// A warm load of `members` of `from` into `into` by the load's own steps: the allocator restored with the members'
/// extents held, each member installed in slot order through one lane, the fold of the load's last install tick,
/// and the members' pairs published.
fn warm_load(
    from: &Storage<TestPlatform>,
    members: &[(AllocationId, u32)],
    into: &Storage<TestPlatform>,
) {
    let source = from.live_pool().expect("a live storage");
    let mut restored = Vec::new();
    let (mut held, mut units_held, mut payload_held) = (Vec::new(), 0, 0);
    {
        let mut access = source.lock().expect("the pool gate");
        let tables = access.tables();
        for &(id, number) in members {
            let slot = id.slot_index();
            let locator = tables.held_locator(slot);
            let (start, units) = (locator.start_unit(), locator.len_units());
            let tail = tables.tails[slot];
            let payload = (source.image.record)
                .payload_of(record_len(units, tail))
                .expect("premise: a member's record length names its payload");
            let word = source.records()[slot].ident.load(Ordering::Relaxed);
            let route = into.route(&key(number)).expect("premise: an index");
            held.push((start, start + u64::from(units)));
            units_held += units as usize;
            payload_held += payload as usize;
            restored.push(Restored {
                id: AllocationId::new(SlotIndex(slot), word::incarnation(word)),
                session: RESTORED_SESSION,
                version: 1,
                key: key(number),
                fingerprint: route.fingerprint(),
                expiry: PortableExpiry {
                    deadline_ns: 1 << 40,
                    lifetime_ms: 1000,
                },
                expires_at_s: 1 << 30,
                locator,
                tail,
                visited: false,
            });
        }
        access.release();
    }
    held.sort_unstable();
    restored.sort_unstable_by_key(|binding| binding.id.slot_index());
    let live = into.live_pool().expect("a live storage");
    let mut access = live.lock().expect("the pool gate");
    let mut tables = access.tables();
    assert!(
        tables.restore_runs(held.iter().copied(), (units_held, payload_held)),
        "premise: the members' extents restore"
    );
    let capture = live.capture_lock().expect("the capture lock");
    let reserve = [restored.len() as u64];
    let mut lane = tables
        .lanes(live, &capture, live.records().len(), &reserve, None)
        .next()
        .expect("one lane");
    for binding in &restored {
        lane.install(binding, WRITER).expect("premise: the install");
    }
    let folds = vec![lane.done()];
    if tables.fold_lanes(live, &capture, folds, None) {
        live.publish_deadline_bound(tables.state.earliest_deadline);
    }
    drop(capture);
    access.release();
    let pairs: Vec<Pair> = restored
        .iter()
        .map(|binding| Pair {
            fingerprint: binding.fingerprint,
            tag: binding.id.record_tag(),
        })
        .collect();
    publish_restored(into, &pairs, &mut WorkBudget::new(1 << 24)).expect("premise: the pairs");
}

/// Each part's count of records out, part 0 first, read under the pool gate. It equals a scan of the slot table
/// for the filling slots of one extent, by the part of each extent's first unit.
fn out(storage: &Storage<TestPlatform>) -> [u8; 8] {
    let live = storage.live_pool().expect("a live storage");
    let mut access = live.lock().expect("the pool gate");
    let mut tables = access.tables();
    let out = tables.extents().records_out();
    let mut filling = [0; 8];
    for slot in 0..SLOTS {
        if live.gate_state(slot).0 != SlotState::Filling {
            continue;
        }
        if let Held::Direct(locator) = tables.held(slot) {
            let start = locator.start_unit();
            filling[begins().iter().rposition(|&begin| begin <= start).unwrap()] += 1;
        }
    }
    access.release();
    assert_eq!(
        out, filling,
        "the counts are the filling slots of one extent"
    );
    out
}

/// A record is out from the placement of its units until its set ends, and each end lowers its part's count
/// once. One reservation stays open in each part, so a second lowering would show. A record is counted in at its
/// completion, where its writes have ended, and neither its publication, nor a publication refused for a key
/// that is present, nor the return behind that refusal lowers the count again. A fill that fails and a
/// reservation cancelled unwritten are counted in at their return, and so is each reservation that its owner
/// drops behind the storage's close.
#[test]
fn every_end_of_a_record_s_set_lowers_its_part_s_count_once() {
    let storage = storage(UNITS, 8);
    let reserve = || {
        let reserved = storage.reserve(Some(4), Some(BODY), &mut generous());
        reserved.expect("premise: the reservation")
    };
    let sum = || {
        out(&storage)
            .iter()
            .map(|&count| u32::from(count))
            .sum::<u32>()
    };
    let open: Vec<_> = (0..8).map(|_| reserve()).collect();
    assert_eq!(out(&storage), [1; 8], "one open record in each part");

    let mut published = reserve();
    assert_eq!(sum(), 9);
    published.mark_written();
    let completed = published.complete(key(0), u64::MAX, &mut generous());
    let Ok(completed) = completed else {
        panic!("premise: the completion");
    };
    assert_eq!(
        out(&storage),
        [1; 8],
        "the completion ends the record's set"
    );
    completed
        .publish(TRIES, &mut generous())
        .expect("premise: the publication");
    assert_eq!(out(&storage), [1; 8]);

    let mut refused = reserve();
    assert_eq!(sum(), 9);
    refused.mark_written();
    let completed = refused.complete(key(0), u64::MAX, &mut generous());
    let Ok(completed) = completed else {
        panic!("premise: the completion");
    };
    let (owner, error) = completed.publish(TRIES, &mut generous()).err().unwrap();
    assert_eq!(error, PublishError::Present);
    let returned = storage.return_allocation(owner.release(), &mut generous());
    assert_eq!(returned, Ok(ReturnOutcome::Returned));
    assert_eq!(
        out(&storage),
        [1; 8],
        "the refusal and its return lower nothing"
    );

    let failed = reserved(&storage, &key(1), &[7; BODY]).expect("premise: the fill");
    assert_eq!(sum(), 9);
    failed.fail(FillFailure::DeviceError);
    service(&storage);
    assert_eq!(out(&storage), [1; 8]);

    let cancelled = reserve();
    assert_eq!(sum(), 9);
    cancelled
        .cancel()
        .expect("premise: an unwritten reservation");
    assert_eq!(out(&storage), [1; 8]);

    // A dropped reservation retires its filling slot, which counts it in; the return of the retired slot's
    // units by the service lowers nothing more.
    drop(reserve());
    assert_eq!(out(&storage), [1; 8]);
    storage.service(&mut generous()).unwrap();
    assert_eq!(out(&storage), [1; 8], "the service lowers nothing more");

    // A reservation dropped while the pool gate is held parks its slot, which stays filling and counted until
    // the service takes the park.
    let parked = reserve();
    let live = storage.live_pool().expect("a live storage");
    let access = live.lock().expect("the pool gate");
    drop(parked);
    access.release();
    assert_eq!(sum(), 9, "a parked slot is still out");
    storage.service(&mut generous()).unwrap();
    assert_eq!(out(&storage), [1; 8]);

    storage.close();
    drop(open);
    assert_eq!(out(&storage), [0; 8]);
}

#[test]
fn an_open_record_sends_the_next_one_to_another_part() {
    let storage = storage(UNITS, 8);
    let mut open = Vec::new();
    let mut parts = Vec::new();
    for _ in 0..9 {
        let reservation = storage.reserve(Some(4), Some(BODY), &mut generous());
        let reservation = reservation.expect("premise: the reservation");
        let start = held_units(&storage, reservation.id()).0;
        parts.push(begins().iter().rposition(|&begin| begin <= start).unwrap());
        open.push(reservation);
    }
    assert_eq!(parts, [6, 3, 5, 2, 4, 1, 7, 0, 6]);
    assert_eq!(out(&storage), [1, 1, 1, 1, 1, 1, 2, 1]);
    open.into_iter().for_each(|reservation| {
        reservation
            .cancel()
            .expect("premise: unwritten reservations");
    });
    assert_eq!(out(&storage), [0; 8]);
}

#[test]
fn new_records_go_round_the_parts_behind_a_load_and_behind_a_warm_load() {
    let (first, second) = (storage(UNITS, 8), storage(UNITS, 8));
    let mut rule = Rule::new();
    let filled: Vec<_> = (0..3).map(|number| fill(&first, number)).collect();
    let parts: Vec<usize> = filled.iter().map(|&(_, part)| part).collect();
    assert_eq!(parts, [6, 5, 4]);
    assert_eq!(parts, (0..3).map(|_| rule.next()).collect::<Vec<_>>());
    let members: Vec<_> = (filled.iter().zip(0..))
        .map(|(&(id, _), number)| (id, number))
        .collect();
    warm_load(&first, &members, &second);
    let parts: Vec<usize> = (3..24).map(|number| fill(&second, number).1).collect();
    assert_eq!(parts[..5], [3, 2, 1, 7, 0]);
    assert_eq!(parts, (3..24).map(|_| rule.next()).collect::<Vec<_>>());
    let taken: std::collections::BTreeSet<usize> = parts[7..14].iter().copied().collect();
    assert_eq!(taken.len(), 7, "seven records take seven parts: {parts:?}");
}

/// A payload of 48 GiB takes eight parts, and so does one of 384 GiB. One unit under 48 GiB gives four, whose stride
/// is one step of 512 MiB above 12 GiB, and a configuration that asks for one part gives the whole payload.
#[test]
fn the_configured_parts_reach_the_allocator_from_a_payload_of_48_gib() {
    let (units, last) = (UNITS as u64, UNITS as u64 - 1);
    assert_eq!(part_of(&storage(UNITS, 8), 0), (0, STRIDE - 16));
    assert_eq!(part_of(&storage(UNITS, 8), last), (7 * STRIDE - 16, units));
    assert_eq!(part_of(&storage(UNITS, 1), last), (0, units));
    assert_eq!(
        part_of(&storage(UNITS - 1, 8), 0),
        (0, 3_145_728 + 131_072 - 16)
    );
    // A share of 48 GiB and one step of 256 MiB, less the prefix's 16 units.
    let wide = part_of(&storage(8 * UNITS, 8), 0);
    assert_eq!(wide, (0, 12_582_912 + 65_536 - 16));
}

#[test]
fn validation_admits_one_part_or_eight_and_one_part_on_a_volume_that_places_in_address_order() {
    let refused = [
        (0, 0, false),
        (2, 0, false),
        (4, 0, false),
        (12, 0, false),
        (16, 0, false),
        (32, 0, false),
        (64, 0, false),
        (64, 4096, true),
        (8, 4096, false),
    ];
    for (parts, write_join, best_fit) in refused {
        let mut config = config(UNITS, parts);
        (config.volume.write_join, config.volume.best_fit) = (write_join, best_fit);
        let refused = ConfigError::PayloadParts {
            payload_parts: parts,
        };
        assert_eq!(config.validate().err(), Some(refused), "{parts} parts");
    }
    let admitted = [
        (1, 0, false),
        (8, 0, false),
        (1, 262_144, false),
        (8, 131_072, true),
    ];
    for (parts, write_join, best_fit) in admitted {
        let mut config = config(UNITS, parts);
        (config.volume.write_join, config.volume.best_fit) = (write_join, best_fit);
        assert!(
            config.validate().is_ok(),
            "{parts} parts, join {write_join}"
        );
    }
}

/// One part of 12,582,912 units holds 213,269 charges of 59 units. Of the eight parts, the first seven hold
/// 27,769 charges each and the last 18,883: three charges less. The low mark's upper bound follows the parts.
#[test]
fn the_low_mark_s_ceiling_is_the_placeable_units_of_the_empty_parts() {
    let ceiling = |parts| config(UNITS, parts).validate().unwrap().placeable_ceiling();
    let eight = (7 * 27_769 + 18_883) * 59;
    assert_eq!((ceiling(1), ceiling(8)), (213_269 * 59, eight));
    let marked = |parts, low_units| {
        let mut config = config(UNITS, parts);
        let marks = super::owner_fixture::floor_marks(&config, 2, 2 * 59 + 1);
        config.volume.maintenance = Some(super::VolumeWatermarks { low_units, ..marks });
        config.validate().map(|_| ())
    };
    assert_eq!(marked(8, eight), Ok(()));
    assert_eq!(marked(1, eight + 1), Ok(()));
    let refused = ConfigError::LowUnitsOutOfRange {
        low_units: eight + 1,
    };
    assert_eq!(marked(8, eight + 1), Err(refused));
}

/// The count of parts stands in no record: each start works it out from the payload. A build of one part filled a volume
/// of 40 GiB from its first unit on, and the last of its records lies across the edge between the first two of the four
/// parts that the volume takes now. The load restores each object where it lay and holds its units, those on both sides of
/// the edge among them. Behind it each new record lies in one part, apart from the restored objects, and all four parts
/// take them.
#[test]
fn a_restart_over_a_volume_filled_in_one_part_restores_each_object_where_it_lay() {
    let (units, slots) = (40 << 18, 47_104);
    let edge = (units as u64 / 4 + (1 << 17)) - 16;
    let from = storage_of(units, 1, slots);
    let count = (edge / 59 + 1) as u32;
    let filled: Vec<_> = (0..count)
        .map(|number| (fill(&from, number).0, number))
        .collect();
    // The load names the last four: the rest were evicted and their units are free.
    let members = &filled[filled.len() - 4..];
    let held = |storage: &Storage<TestPlatform>| -> Vec<(u64, u32)> {
        (members.iter())
            .map(|&(id, _)| held_units(storage, id))
            .collect()
    };
    let before = held(&from);
    let (start, len) = before[3];
    assert!(
        start < edge && edge < start + u64::from(len),
        "premise: {start} across {edge}"
    );
    let into = storage_of(units, 8, slots);
    assert_eq!(part_of(&into, 0), (0, edge), "premise: four parts");
    warm_load(&from, members, &into);
    assert_eq!(held(&into), before);
    // The four objects adjoin, so one free run ends where the first begins and the other begins where the last ends.
    let (first, end) = (before[0].0, start + u64::from(len));
    assert_eq!(end - first, 4 * 59, "premise: {before:?}");
    assert_eq!(
        free_set(&into),
        [(0, first), (end, units as u64 - end)],
        "each unit of the object across {edge} is held"
    );
    let mut taken = [0; 4];
    for number in count..count + 40 {
        let (id, _) = fill(&into, number);
        let (start, len) = held_units(&into, id);
        let (begin, end) = part_of(&into, start);
        assert!(
            start + u64::from(len) <= end,
            "record {number} crosses an edge"
        );
        assert!(
            apart((start, len), &before),
            "record {number} at {start} among {before:?}"
        );
        taken[(begin / edge) as usize] += 1;
    }
    // By hand: the four free runs are level but for the 252 units of the four objects and the prefix, about four
    // records, which the first two parts sit out. So 40 records are 11 for a whole part and 6 or more for part 0.
    assert!(
        taken.iter().all(|count| (6..=12).contains(count)),
        "{taken:?}"
    );
}

#[test]
fn a_build_of_one_part_restores_each_object_of_a_volume_that_four_parts_filled() {
    let units = 40 << 18;
    let from = storage(units, 8);
    let filled: Vec<_> = (0..12)
        .map(|number| (fill(&from, number).0, number))
        .collect();
    let held = |storage: &Storage<TestPlatform>| -> Vec<(u64, u32)> {
        (filled.iter())
            .map(|&(id, _)| held_units(storage, id))
            .collect()
    };
    let before = held(&from);
    let mut begins: Vec<u64> = (before.iter())
        .map(|&(start, _)| part_of(&from, start).0)
        .collect();
    begins.sort_unstable();
    begins.dedup();
    assert!(begins.len() > 1, "premise: {begins:?}");
    let into = storage(units, 1);
    assert_eq!(part_of(&into, 0), (0, units as u64), "premise: one part");
    warm_load(&from, &filled, &into);
    assert_eq!(held(&into), before);
    let new = held_units(&into, fill(&into, 12).0);
    assert!(apart(new, &before), "{new:?} among {before:?}");
}
