//! Tests of `Storage::capture_visit`: batch bounds, agreement with single-slot visits, a panicking sink, and extent words across members.

use super::gate::GateError;
use super::publish_tests::{TRIES, budget, completed, index_config, key, storage};
use super::{CaptureError, SideMark, Unvisited};

/// These tests expect pass 1 refusals to carry `SideMark::Clear`.
fn refused(error: CaptureError) -> Result<usize, Unvisited> {
    Err(Unvisited {
        error,
        side_list: SideMark::Clear,
    })
}

fn finish(s: &super::owner::Storage<super::test_platform::TestPlatform>) {
    drop(s.pool().capture_lock().unwrap().finish());
}

/// A capture start that reads the epoch before a wholesale replacement and the readiness word after it refuses
/// `Unavailable`, so no pass starts under a stale epoch; the refusal follows a try of the capture mutex that landed
/// and raises nothing in the pool's count of lost tries. The next start, with no replacement between its reads, runs.
#[test]
fn a_start_straddling_a_replacement_refuses_unavailable() {
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    super::capture::REPLACE_AFTER_EPOCH.with(|at| at.set(true));
    let straddled = s.start_capture(16, true, 16);
    super::capture::REPLACE_AFTER_EPOCH.with(|at| at.set(false));
    assert_eq!(straddled.err(), Some(CaptureError::Unavailable));
    assert_eq!(
        s.capture_lost(),
        0,
        "the start's try of the capture mutex landed: its refusal is no lost try"
    );
    s.start_capture(16, true, 16).unwrap();
    finish(&s);
}

/// When `CaptureBusy` fires, `capture_membership_lock` returns
/// `GateError::Contended` and leaves the mutex free: `capture_lock` then
/// takes it, and `capture_membership_lock` takes it after `disarm`. The
/// point is counted: a taker reads a fired point as a lost try, so each
/// fired point raises the pool's count of lost tries by one, as the try
/// that finds the mutex held does.
#[test]
fn a_fired_capture_busy_point_leaves_the_mutex_free() {
    use crate::sim::chaos::{acting, arm, sites};
    use std::{cell::RefCell, rc::Rc};
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    let lost = || s.pool_report().expect("a live pool").capture_lost;
    let chooser = Rc::new(RefCell::new(crate::sim::choice::Chooser::record(
        7,
        &sites(1),
    )));
    let incarnation = chooser.borrow_mut().launch(1);
    let armed = arm(&chooser, (1, incarnation), [0, 1, 0]);
    assert_eq!(
        acting(|| s.pool().capture_membership_lock()).err(),
        Some(GateError::Contended)
    );
    drop(acting(|| s.pool().capture_lock()).expect("a free mutex"));
    assert_eq!(armed.disarm(), None);
    assert_eq!(chooser.borrow().decisions(), 1);
    drop(acting(|| s.pool().capture_membership_lock()).expect("a free mutex"));
    assert_eq!(
        lost(),
        1,
        "the fired point over a free mutex is one lost try"
    );

    let held = s.pool().capture_lock().expect("a free mutex");
    let armed = arm(&chooser, (1, incarnation), [0, 1, 0]);
    assert_eq!(
        acting(|| s.pool().capture_membership_lock()).err(),
        Some(GateError::Contended)
    );
    assert_eq!(
        chooser.borrow().decisions(),
        2,
        "the point decides ahead of the mutex try"
    );
    assert_eq!(armed.disarm(), None);
    assert_eq!(
        acting(|| s.pool().capture_membership_lock()).err(),
        Some(GateError::Contended)
    );
    assert_eq!(chooser.borrow().decisions(), 2);
    drop(held);
    assert_eq!(
        lost(),
        3,
        "the fired point over a held mutex and the try that found it held are one lost try each"
    );
}

/// Batches of five slots emit the entries a one-slot-per-call pass emits, in slot order, and no batch visits more than five slots.
#[test]
fn batched_visits_emit_the_single_slot_entries() {
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    for n in 0..10 {
        completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap();
    }
    s.start_capture(16, true, 16).unwrap();
    let (mut batched, mut visits) = (Vec::new(), Vec::new());
    loop {
        let visited = s.capture_visit(1, 5, |e| batched.push(e.clone())).unwrap();
        if visited == 0 {
            break;
        }
        visits.push(visited);
    }
    assert!(visits.iter().all(|&visited| visited <= 5));
    assert_eq!(visits.iter().sum::<usize>(), 16);
    assert_eq!(s.capture_saved(1).unwrap(), Vec::new().into());
    finish(&s);
    s.start_capture(16, true, 16).unwrap();
    let single: Vec<_> = (0..16).filter_map(|_| s.capture_next(2).unwrap()).collect();
    assert_eq!(s.capture_next(2), Ok(None));
    assert_eq!(batched.len(), 10);
    assert_eq!(batched, single);
}

/// `capture_visit` returns `Err(CaptureError::InvalidConfig)` for `max == 0` and preserves the cursor, reserving `Ok(0)` for the end of the walk.
#[test]
fn a_zero_batch_is_refused_and_leaves_the_cursor_in_place() {
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
    s.start_capture(4, true, 4).unwrap();
    assert_eq!(
        s.capture_visit_marked(1, 0, |_| {}),
        refused(CaptureError::InvalidConfig)
    );
    let mut seen = 0;
    assert_eq!(s.capture_visit(1, 4, |_| seen += 1), Ok(4));
    assert_eq!(seen, 1);
    assert_eq!(s.capture_visit(1, 4, |_| {}), Ok(0));
}

/// A sink that panics abandons the pass without poisoning capture serialization, so the next visit reports `Abandoned` and membership changes still commit.
#[test]
fn a_panicking_sink_abandons_the_pass_and_keeps_membership_usable() {
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    let a = completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
    s.start_capture(4, true, 4).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.capture_visit(1, 4, |_| panic!("sink"))
    }));
    assert!(caught.is_err());
    assert_eq!(
        s.capture_visit_marked(1, 4, |_| {}),
        refused(CaptureError::Abandoned)
    );
    assert!(s.pool().capture_lock().is_ok());
    s.remove(&key(1), a, TRIES, &mut budget()).unwrap();
    completed(&s, key(2)).publish(TRIES, &mut budget()).unwrap();
}

/// A member whose record names a sequence block it does not own panics `capture_visit`; afterwards `capture_lock` and `try_lock_quiet` report `Poisoned`.
#[test]
fn a_corrupt_member_poisons_the_gate_and_capture_serialization() {
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    let a = completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
    let handle = super::held::Held::Sequence {
        block: super::blocks::Block(0),
        count: 2,
    };
    s.pool().records()[a.slot_index()].set_locator(handle.locator());
    s.start_capture(4, true, 4).unwrap();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.capture_visit(1, 4, |_| {})
    }));
    assert!(caught.is_err());
    assert_eq!(s.pool().capture_lock().err(), Some(GateError::Poisoned));
    assert_eq!(s.pool().try_lock_quiet().err(), Some(GateError::Poisoned));
}

/// A destructor of a thread that is already unwinding visits a corrupt member and catches the table-walk panic. Guards taken there release unpoisoned on drop, so the visit poisons both locks itself: afterwards `try_lock_quiet` and `capture_lock` report `Poisoned`, every capture call reports `Poisoned`, and a membership change still recovers the guard.
#[test]
fn a_corrupt_member_walked_during_unwinding_poisons_the_gate_and_capture_serialization() {
    type Fixture = super::owner::Storage<super::test_platform::TestPlatform>;
    struct VisitsOnDrop<'a>(&'a Fixture);
    impl Drop for VisitsOnDrop<'_> {
        fn drop(&mut self) {
            let s = self.0;
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                s.capture_visit(1, 4, |_| {})
            }));
            assert!(caught.is_err());
        }
    }
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    let a = completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
    let handle = super::held::Held::Sequence {
        block: super::blocks::Block(0),
        count: 2,
    };
    s.pool().records()[a.slot_index()].set_locator(handle.locator());
    s.start_capture(4, true, 4).unwrap();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _visitor = VisitsOnDrop(&s);
        panic!("an unrelated panic with a live visitor");
    }));
    assert!(outcome.is_err());
    assert_eq!(s.pool().try_lock_quiet().err(), Some(GateError::Poisoned));
    assert_eq!(s.pool().capture_lock().err(), Some(GateError::Poisoned));
    let poisoned = Err(CaptureError::Poisoned);
    assert_eq!(
        s.capture_visit_marked(1, 4, |_| {}),
        refused(CaptureError::Poisoned)
    );
    assert_eq!(s.capture_next(1).map(|_| 0), poisoned);
    assert_eq!(s.capture_side_len(1), poisoned);
    assert_eq!(s.capture_saved(1).map(|_| 0), poisoned);
    assert_eq!(s.submit_capture_unit(1, || 0), poisoned);
    assert_eq!(s.start_capture(4, true, 4).map(|_| 0), poisoned);
    assert_eq!(s.require_suffix().map(|()| 0), poisoned);
    assert_eq!(s.with_suffix(|_| 0), poisoned);
    assert!(s.pool().capture_membership_guard().is_ok());
    assert_eq!(s.pool().capture_lock().err(), Some(GateError::Poisoned));
}

/// One batch that visits a three-extent sequence and a one-extent member hands each member exactly its own extent words, so the refilled entry keeps no words from an earlier member.
#[test]
fn the_refilled_entry_carries_only_its_members_extents() {
    use super::publish_tests::{PAGE, storage_config, storage_from};
    let mut cfg = storage_config(4);
    cfg.volume = crate::storage::test_volume(512 * super::IO_UNIT, 4);
    cfg.volume.block_roots = 1;
    cfg.body_cap = 200_000;
    let mut s = storage_from(
        &cfg,
        &index_config(&[4], (1, 1), 2),
        super::test_platform::TestPlatform::heap(PAGE),
    );
    let long = completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
    let object = super::sequence_tests::published_sequence(&s, long, 3);
    let words: Vec<_> = object.extents.iter().map(|l| l.bits()).collect();
    let short = completed(&s, key(2)).publish(TRIES, &mut budget()).unwrap();
    s.start_capture(4, true, 4).unwrap();
    let mut captured = Vec::new();
    while s.capture_visit(1, 4, |e| captured.push(e.clone())).unwrap() > 0 {}
    let of = |id: super::AllocationId| {
        captured
            .iter()
            .find(|e| e.allocation == id.record_tag())
            .unwrap()
    };
    assert_eq!(captured.len(), 2);
    assert_eq!(of(long).extents, words);
    assert_eq!(of(short).extents.len(), 1);
    finish(&s);
    s.close();
    for _ in 0..8 {
        s.close_service(&mut super::WorkBudget::new(4096)).unwrap();
    }
    let _ = s.certify(&mut budget()).unwrap();
    for _ in 0..8 {
        s.service(&mut budget()).unwrap();
    }
    super::test_platform::finalize(&mut s).unwrap();
}

/// The corrupt snapshot member of the removal tests below: published before the pass starts, its locator rewritten into a sequence handle it does not own, so the removal's side-list copy panics in `capture_entry`.
fn corrupt_member_under_a_pass() -> (
    super::owner::Storage<super::test_platform::TestPlatform>,
    super::AllocationId,
) {
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    let a = completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
    let handle = super::held::Held::Sequence {
        block: super::blocks::Block(0),
        count: 2,
    };
    s.pool().records()[a.slot_index()].set_locator(handle.locator());
    s.start_capture(4, true, 4).unwrap();
    (s, a)
}

/// A removal whose side-list copy panics on a corrupt member, on a thread that is not unwinding, poisons the pool gate and the capture mutex.
#[test]
fn a_removal_walk_panic_poisons_the_gate_and_capture_serialization() {
    let (s, a) = corrupt_member_under_a_pass();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        s.remove(&key(1), a, TRIES, &mut budget())
    }));
    assert!(caught.is_err());
    assert_eq!(s.pool().try_lock_quiet().err(), Some(GateError::Poisoned));
    assert_eq!(s.pool().capture_lock().err(), Some(GateError::Poisoned));
}

/// The same removal made by a destructor of a thread that is already unwinding, its panic caught there. Guards taken there release unpoisoned on drop, so the removal poisons both locks itself: afterwards `try_lock_quiet` and `capture_lock` report `Poisoned`, a capture call reports `Poisoned`, and a membership change still recovers the guard.
#[test]
fn a_removal_walk_panic_during_unwinding_poisons_the_gate_and_capture_serialization() {
    type Fixture = super::owner::Storage<super::test_platform::TestPlatform>;
    struct RemovesOnDrop<'a>(&'a Fixture, super::AllocationId);
    impl Drop for RemovesOnDrop<'_> {
        fn drop(&mut self) {
            let (s, a) = (self.0, self.1);
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                s.remove(&key(1), a, TRIES, &mut budget())
            }));
            assert!(caught.is_err());
        }
    }
    let (s, a) = corrupt_member_under_a_pass();
    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let _remover = RemovesOnDrop(&s, a);
        panic!("an unrelated panic with a live remover");
    }));
    assert!(outcome.is_err());
    assert_eq!(s.pool().try_lock_quiet().err(), Some(GateError::Poisoned));
    assert_eq!(s.pool().capture_lock().err(), Some(GateError::Poisoned));
    assert_eq!(
        s.capture_visit_marked(1, 4, |_| {}),
        refused(CaptureError::Poisoned)
    );
    assert!(s.pool().capture_membership_guard().is_ok());
}

/// A removal with no pass in flight copies no entry and takes no pool hold: the member leaves the membership through `capture_unpublish` under the capture mutex alone, after its mapping ended. A member whose locator names neither an extent nor a sequence panics there, in `capture_rows`, and the interrupted membership change leaves capture serialization poisoned, on a thread that is not unwinding and in a removal made by a destructor of an unwinding thread, whose mutex guard would release unpoisoned on drop.
#[test]
fn a_removal_unpublish_panic_poisons_capture_serialization_even_during_unwinding() {
    use super::held::{DIRECT_UNITS, Held};
    type Fixture = super::owner::Storage<super::test_platform::TestPlatform>;
    struct RemovesOnDrop<'a>(&'a Fixture, super::AllocationId, &'a std::cell::Cell<bool>);
    impl Drop for RemovesOnDrop<'_> {
        fn drop(&mut self) {
            let (s, a) = (self.0, self.1);
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                s.remove(&key(1), a, TRIES, &mut budget())
            }));
            let in_rows = caught.is_err_and(|payload| {
                payload.downcast_ref::<&str>().is_some_and(|text| {
                    *text == "a member's locator names neither an extent nor a sequence"
                })
            });
            self.2.set(in_rows);
        }
    }
    for unwinding in [false, true] {
        let s = storage(4, &index_config(&[4], (1, 1), 2));
        let a = completed(&s, key(1)).publish(TRIES, &mut budget()).unwrap();
        let record = &s.pool().records()[a.slot_index()];
        let neither =
            super::ExtentLocator::new(record.locator().start_unit(), DIRECT_UNITS + 1).unwrap();
        assert_eq!(Held::decode(neither), None, "premise");
        record.set_locator(neither);
        let in_rows = std::cell::Cell::new(false);
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let remover = RemovesOnDrop(&s, a, &in_rows);
            if unwinding {
                panic!("an unrelated panic with a live remover");
            }
            drop(remover);
        }));
        assert_eq!(outcome.is_err(), unwinding, "premise");
        assert!(
            in_rows.get(),
            "premise: the removal panics in capture_rows, unwinding={unwinding}"
        );
        assert_eq!(
            s.pool().capture_lock().err(),
            Some(GateError::Poisoned),
            "unwinding={unwinding}"
        );
        assert!(s.pool().capture_membership_guard().is_ok());
    }
}

/// The removal ends its mapping under the key's shard gate, so the same panic poisons that gate as well (`gate.rs`: "A holder that panics poisons the gate on release"), on a thread that is not unwinding and in a removal made by a destructor while its thread unwinds from another panic: the shard guard, taken during the unwind, would release open on drop.
#[test]
fn a_removal_walk_panic_poisons_the_shard_gate_even_during_unwinding() {
    type Fixture = super::owner::Storage<super::test_platform::TestPlatform>;
    struct RemovesOnDrop<'a>(&'a Fixture, super::AllocationId);
    impl Drop for RemovesOnDrop<'_> {
        fn drop(&mut self) {
            let (s, a) = (self.0, self.1);
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                s.remove(&key(1), a, TRIES, &mut budget())
            }));
            assert!(caught.is_err());
        }
    }
    for unwinding in [false, true] {
        let (s, a) = corrupt_member_under_a_pass();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let remover = RemovesOnDrop(&s, a);
            if unwinding {
                panic!("an unrelated panic with a live remover");
            }
            drop(remover);
        }));
        assert_eq!(outcome.is_err(), unwinding, "premise");
        let index = s.index.as_ref().unwrap();
        let poisoned = (0..index.geometry.shards().len())
            .filter_map(|shard| index.image.shard(crate::index::ShardIndex(shard)))
            .filter(|shard| {
                // SAFETY: the index mapping is live.
                let gate = unsafe { shard.gate(&index.mapping) };
                gate.try_lock().err() == Some(GateError::Poisoned)
            })
            .count();
        assert_eq!(
            poisoned, 1,
            "the removal's panic poisons its shard gate, unwinding={unwinding}"
        );
    }
}

/// The close sweep removes each occupant under the shard hold its read took (`closing.rs` `read_run`, ended inside `Storage::remove_held`), so the side-list copy's panic poisons that shard gate as well (`gate.rs`: "A holder that panics poisons the gate on release"), on a thread that is not unwinding and in a close service called by a destructor while its thread unwinds from another panic: the shard guard, taken during the unwind, would release open on drop.
#[test]
fn a_close_sweep_removal_panic_poisons_the_shard_gate_even_during_unwinding() {
    type Fixture = super::owner::Storage<super::test_platform::TestPlatform>;
    struct SweepsOnDrop<'a>(&'a Fixture);
    impl Drop for SweepsOnDrop<'_> {
        fn drop(&mut self) {
            let s = self.0;
            let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                s.close_service(&mut budget())
            }));
            assert!(caught.is_err(), "premise: the sweep's removal panics");
        }
    }
    for unwinding in [false, true] {
        let (s, _) = corrupt_member_under_a_pass();
        s.close();
        let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let sweeper = SweepsOnDrop(&s);
            if unwinding {
                panic!("an unrelated panic with a live sweeper");
            }
            drop(sweeper);
        }));
        assert_eq!(outcome.is_err(), unwinding, "premise");
        assert_eq!(
            s.close_service(&mut budget()).err(),
            Some(super::closing::CloseError::Poisoned),
            "premise: the sweep's panic poisons the close cursor, unwinding={unwinding}"
        );
        let index = s.index.as_ref().unwrap();
        let poisoned = (0..index.geometry.shards().len())
            .filter_map(|shard| index.image.shard(crate::index::ShardIndex(shard)))
            .filter(|shard| {
                // SAFETY: the index mapping is live.
                let gate = unsafe { shard.gate(&index.mapping) };
                gate.try_lock().err() == Some(GateError::Poisoned)
            })
            .count();
        assert_eq!(
            poisoned, 1,
            "the sweep's panic poisons the occupant's shard gate, unwinding={unwinding}"
        );
    }
}

/// The storage's answer to a PUT's reservation, held to the log's own verdict on the same record. A seeded walk
/// asks [`Storage::admits_fill_record`](super::owner::Storage::admits_fill_record) for a fill of some count of
/// extents and then offers the log the widest record such a fill appends, a REPLACE of that many extents, through
/// the log's own append. The answer is `HistoryFull` where the append refuses `Exhausted` or `Capacity`,
/// `HistoryUnready` where it refuses `Reserved` or `Uncertified`, and `Ok` where it lands or refuses `Body`,
/// `Queue` or `Stalled`, which stay the publication's. Behind each refusal the walk does what clears it (a higher
/// reserved end, the sealed blocks written and certified, a higher floor), so it passes every arm of the plan
/// before the tenure's bound ends it. A log that is not required answers `Ok`, a required log that never opened
/// `HistoryUnready`, and a log closed behind its open `Ok`, since its refusal is the publication's.
///
/// The walk's limits reach neither a full queue nor a stalled block, so two rows behind it hold those. In each a
/// first record is sealed into a block that no writer takes, with both ends past the next record. Under a queue of
/// one block the log's append of a second record refuses `Queue`, and under an age bound of ten nanoseconds an
/// append a hundred later refuses `Stalled`; the reservation answers `Ok` in both.
#[test]
fn the_reservation_s_answer_holds_to_the_log_s_own_verdict_on_the_fill_s_widest_record() {
    use super::FillReserveError::{HistoryFull, HistoryUnready};
    use super::recovery::delta::{Cause, Record, UNIT_LEN, identity_of};
    use super::recovery::delta_tests::{SESSION, shard, wide};
    use super::recovery::suffix::{SuffixLimits, SuffixRefusal as Refusal};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    const REGION: u64 = 6;
    let replace = |extents: usize| Record::Replace {
        old: identity_of(&wide(0, 0, 1)),
        cause: Cause::Evict,
        new: wide(1, 100, extents),
    };
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    assert_eq!(
        s.admits_fill_record(1),
        Ok(()),
        "a log that is not required"
    );
    s.with_suffix(|log| log.require()).unwrap();
    assert_eq!(
        (
            s.admits_fill_record(1),
            s.with_suffix(|log| log.append(0, &replace(1)))
        ),
        (Err(HistoryUnready), Ok(Err(Refusal::Closed))),
        "a required log that never opened"
    );
    // The log starts two blocks past the floor, so its capacity lies two blocks under its bound, and it holds one
    // reserved block and an allowance of three uncertified ones.
    let limits = SuffixLimits {
        flush_ns: 1,
        queue_blocks: 4,
        oldest_ns: 1 << 40,
        uncertified: 3,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + REGION,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let (start, mut floor) = (4, 2);
    let own = Suffix {
        session: SESSION,
        start,
        certified: start,
        end: start + 1,
    };
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    let opened = s.with_suffix(|log| log.open(identity, (limits, &layout), own, floor));
    assert_eq!(opened, Ok(true), "premise: the log opens");
    let mut rng = crate::storage::seeded::SplitMix64::new(0x3568);
    let mut seen = std::collections::BTreeSet::new();
    for step in 0..4_000 {
        let extents = [1, 2, 3, 40, 300, 2115][(rng.next_u64() % 6) as usize];
        let asked = s.admits_fill_record(extents as u32);
        let verdict = (s.with_suffix(|log| log.append(step, &replace(extents)))).unwrap();
        let expected = match verdict {
            Ok(_) | Err(Refusal::Body | Refusal::Queue | Refusal::Stalled) => Ok(()),
            Err(Refusal::Exhausted | Refusal::Capacity) => Err(HistoryFull),
            Err(Refusal::Reserved | Refusal::Uncertified) => Err(HistoryUnready),
            Err(Refusal::Closed) => panic!("premise: the log stays open"),
        };
        assert_eq!(
            asked, expected,
            "step {step}, {extents} extents: the log's own verdict is {verdict:?}"
        );
        seen.insert(format!("{:?}", verdict.map(drop)));
        let cleared = s.with_suffix(|log| match verdict {
            Err(Refusal::Reserved) => log.extend(log.recorded().end + 1),
            Err(Refusal::Capacity) => {
                floor += 1;
                log.covered(floor);
            }
            Err(Refusal::Uncertified | Refusal::Queue) => {
                log.seal_cut();
                let mut unit = Box::new([0; UNIT_LEN]);
                while let Some(lsn) = log.take(&mut unit) {
                    log.written(lsn);
                }
                log.certified(log.durable());
            }
            _ => {}
        });
        cleared.unwrap();
        if verdict == Err(Refusal::Exhausted) {
            break;
        }
    }
    let arms = [
        "Ok(())",
        "Err(Body)",
        "Err(Exhausted)",
        "Err(Capacity)",
        "Err(Reserved)",
        "Err(Uncertified)",
    ];
    for arm in arms {
        assert!(seen.contains(arm), "the walk passed {arm}: {seen:?}");
    }
    s.with_suffix(|log| log.close()).unwrap();
    assert_eq!(
        (
            s.admits_fill_record(1),
            s.with_suffix(|log| log.append(0, &replace(1)))
        ),
        (Ok(()), Ok(Err(Refusal::Closed))),
        "a log closed behind its open stays with the publication's guard"
    );
    for (queue_blocks, (flush_ns, oldest_ns), refusal) in [
        (1, (1 << 40, 1 << 50), Refusal::Queue),
        (4, (5, 10), Refusal::Stalled),
    ] {
        let s = storage(16, &index_config(&[16], (1, 1), 2));
        let limits = SuffixLimits {
            flush_ns,
            queue_blocks,
            oldest_ns,
            uncertified: 3,
        };
        let own = Suffix {
            session: SESSION,
            start: 0,
            certified: 0,
            end: 4,
        };
        s.with_suffix(|log| log.require()).unwrap();
        let opened = s.with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
        assert_eq!(opened, Ok(true), "premise: the log opens");
        let sealed = s.with_suffix(|log| (log.append(0, &replace(1)).is_ok(), log.seal_cut()));
        assert_eq!(
            sealed,
            Ok((true, 1)),
            "premise: one sealed block that no writer took"
        );
        assert_eq!(
            (
                s.admits_fill_record(1),
                s.with_suffix(|log| log.append(100, &replace(1)))
            ),
            (Ok(()), Ok(Err(refusal))),
            "a refusal the reservation leaves to the publication"
        );
    }
}

/// The record a reservation plans is a REPLACE of the FILL's extents, to the byte. An atomic block holds 3,980
/// payload bytes behind a lead of 10, and each record's part takes a header of 16. 24 REPLACE records of one
/// extent, 57 + 72 + 8 = 137 body bytes each, bring the open block to 10 + 24 × 153 = 3,682 bytes, which leaves a
/// part 3,980 - 3,682 - 16 = 282 body bytes. A REPLACE of 19 extents, 57 + 72 + 8 × 19 = 281 bytes, ends in the
/// open block and the reservation answers `Ok`. One of 20 extents, 289 bytes, ends in the next block, the
/// reserved end, and the answer is `HistoryUnready`. An INSERT of 20 extents, 232 bytes, would end in the open
/// block, so a plan that leaves the incumbent's identity out answers `Ok` there. The log's own append of each
/// record agrees.
#[test]
fn a_reservation_plans_a_replace_of_the_fill_s_extents_to_the_byte() {
    use super::FillReserveError::HistoryUnready;
    use super::recovery::delta::{Cause, Record, identity_of};
    use super::recovery::delta_tests::{SESSION, shard, wide};
    use super::recovery::suffix::{SuffixLimits, SuffixRefusal as Refusal};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    let replace = |extents: usize| Record::Replace {
        old: identity_of(&wide(0, 0, 1)),
        cause: Cause::Evict,
        new: wide(1, 100, extents),
    };
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    // No flush comes due, so the open block takes every record that fits it, and the log holds one reserved block
    // under a capacity and a bound that lie past it.
    let limits = SuffixLimits {
        flush_ns: 1 << 40,
        queue_blocks: 4,
        oldest_ns: 1 << 50,
        uncertified: 3,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 6,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 1,
    };
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    s.with_suffix(|log| log.require()).unwrap();
    let opened = s.with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
    assert_eq!(opened, Ok(true), "premise: the log opens");
    for now in 0..24 {
        let appended = s.with_suffix(|log| log.append(now, &replace(1))).unwrap();
        assert!(
            appended.is_ok(),
            "premise: record {now} lands: {appended:?}"
        );
    }
    assert_eq!(
        s.with_suffix(|log| log.head()),
        Ok(0),
        "premise: the 24 records lie in the open block"
    );
    assert_eq!(
        (s.admits_fill_record(19), s.admits_fill_record(20)),
        (Ok(()), Err(HistoryUnready))
    );
    let appended =
        s.with_suffix(|log| (log.append(24, &replace(20)), log.append(24, &replace(19))));
    assert!(
        matches!(appended, Ok((Err(Refusal::Reserved), Ok(_)))),
        "the log's own verdicts on the two records: {appended:?}"
    );
}

/// A tenure's suffix holds the payload of 1,027 blocks, 1,027 × 3,980 = 4,087,460 bytes of record bodies and
/// part headers, and the log refuses a record that would pass it as it refuses one at its capacity. The
/// reservation's question reads that payload. A REPLACE of one extent, the widest record of a one-extent FILL,
/// takes 137 body bytes and one part header of 16, 153 bytes, and each record here is sealed into a block of its
/// own. The region and the uncertified allowance lie far past these blocks.
///
/// - Behind 26,707 records 1,289 bytes are left, which the widest record of a FILL of 143 extents fills to the
///   byte in an empty block: 57 + 72 + 8 × 143 body bytes and one part header. The question for 143 extents
///   answers `Ok`.
/// - 26,714 records take 4,087,242 bytes and leave 218, one such record's room and no more: the log answers the
///   question `Ok` and the storage answers `Ok`.
/// - The log takes that record, which leaves 65 bytes, and the next record's block is the reserved end. The
///   payload and the reserved end both refuse that record, and the answer is the payload's: the log answers
///   `Capacity`, the storage `HistoryFull`, and the log's own append of a further record is refused `Capacity`.
/// - With the reserved end raised to the region's end, far past that block, the payload alone refuses, with the
///   same answers.
/// - The log's last `seal_cut` saved its head and the payload it counted. A floor one block below that cut
///   takes nothing off the count and leaves both answers. A floor at the cut takes the saved count off: the log
///   and the storage answer `Ok`, and the log takes a further record.
#[test]
fn a_reservation_is_refused_as_full_where_the_fill_s_widest_record_would_pass_the_tenure_s_payload()
{
    use super::FillReserveError::HistoryFull;
    use super::recovery::delta::{Cause, Record, UNIT_LEN, identity_of, payload_cap};
    use super::recovery::delta_tests::{SESSION, shard, wide};
    use super::recovery::suffix::{SuffixLimits, SuffixRefusal as Refusal};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    const REGION: u64 = 32_768;
    const RECORDS: u64 = 26_714;
    // Behind `FITTED` records the room left is the widest record of a FILL of `FITTING` extents, to the byte.
    const FITTED: u64 = 26_707;
    const FITTING: u32 = 143;
    assert_eq!(
        payload_cap(),
        4_087_460,
        "premise: the payload of 1,027 blocks"
    );
    let replace = Record::Replace {
        old: identity_of(&wide(0, 0, 1)),
        cause: Cause::Evict,
        new: wide(1, 100, 1),
    };
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    let limits = SuffixLimits {
        flush_ns: 1 << 40,
        queue_blocks: 4,
        oldest_ns: 1 << 50,
        uncertified: 1 << 40,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + REGION,
        slots: 0,
        slot_units: 0,
        entries: 0,
    };
    // The reserved end is the block of the first record the payload refuses.
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: RECORDS + 1,
    };
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    s.with_suffix(|log| log.require()).unwrap();
    let opened = s.with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
    assert_eq!(opened, Ok(true), "premise: the log opens");
    // One record a block: each append is sealed and its block written, so no record shares a part's header.
    let mut unit = Box::new([0; UNIT_LEN]);
    let mut sealed = |now: u64| {
        s.with_suffix(|log| {
            let appended = log.append(now, &replace).map(drop);
            log.seal_cut();
            while let Some(lsn) = log.take(&mut unit) {
                log.written(lsn);
            }
            appended
        })
    };
    for now in 0..FITTED {
        assert_eq!(sealed(now), Ok(Ok(())), "premise: record {now} lands");
    }
    assert_eq!(
        (
            s.with_suffix(|log| (log.payload_left(), log.admits_fill(FITTING as usize))),
            s.admits_fill_record(FITTING)
        ),
        (Ok((1_289, Ok(()))), Ok(())),
        "1,289 bytes of the payload are left, which the widest record of 143 extents fills to the byte"
    );
    for now in FITTED..RECORDS {
        assert_eq!(sealed(now), Ok(Ok(())), "premise: record {now} lands");
    }
    assert_eq!(
        (
            s.with_suffix(|log| (log.head(), log.admits_fill(1))),
            s.admits_fill_record(1)
        ),
        (Ok((RECORDS, Ok(()))), Ok(())),
        "218 bytes of the payload are left, one such record's room"
    );
    assert_eq!(sealed(RECORDS), Ok(Ok(())), "the log takes that record");
    assert_eq!(
        (
            s.with_suffix(|log| (log.reserved(), log.admits_fill(1))),
            s.admits_fill_record(1)
        ),
        (Ok((RECORDS + 1, Err(Refusal::Capacity))), Err(HistoryFull)),
        "65 bytes of the payload are left, and the record's block is the reserved end"
    );
    assert_eq!(
        sealed(RECORDS + 1),
        Ok(Err(Refusal::Capacity)),
        "the log's own verdict on a further record"
    );
    let far = s.with_suffix(|log| {
        log.extend(REGION);
        (log.reserved(), log.admits_fill(1))
    });
    assert_eq!(
        (far, s.admits_fill_record(1)),
        (Ok((REGION, Err(Refusal::Capacity))), Err(HistoryFull)),
        "with the reserved end far past the block the payload alone refuses"
    );
    assert_eq!(
        sealed(RECORDS + 1),
        Ok(Err(Refusal::Capacity)),
        "the log's own verdict under the raised end"
    );
    let below = s.with_suffix(|log| {
        log.covered(log.cut() - 1);
        (log.cut(), log.admits_fill(1))
    });
    assert_eq!(
        (below, s.admits_fill_record(1)),
        (Ok((RECORDS + 1, Err(Refusal::Capacity))), Err(HistoryFull)),
        "a floor one block below the saved cut takes nothing off the count"
    );
    let reached = s.with_suffix(|log| {
        log.covered(log.cut());
        log.admits_fill(1)
    });
    assert_eq!(
        (reached, s.admits_fill_record(1)),
        (Ok(Ok(())), Ok(())),
        "a floor at the saved cut takes the saved count off"
    );
    assert_eq!(
        sealed(RECORDS + 2),
        Ok(Ok(())),
        "the log takes a record of that width"
    );
}

/// A poisoned capture leaves a PUT's reservation to the publication's guard. Under a required log that never
/// opened, which the reservation answers `HistoryUnready` while the capture is whole, the reservation behind the
/// poison reads no log and answers `Ok`, and the try counts as no lost one.
#[test]
fn a_reservation_under_a_poisoned_capture_reads_no_log_and_answers_ok() {
    use super::FillReserveError::HistoryUnready;
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    s.with_suffix(|log| log.require()).unwrap();
    assert_eq!(
        s.admits_fill_record(1),
        Err(HistoryUnready),
        "premise: the whole capture's answer"
    );
    s.pool().capture_lock().unwrap().poison();
    assert_eq!(
        s.with_suffix(|_| ()),
        Err(CaptureError::Poisoned),
        "premise: a poisoned capture"
    );
    assert_eq!((s.admits_fill_record(1), s.capture_lost()), (Ok(()), 0));
}

/// A storage that is still coming up is not asked for its log. Under a required log that never opened the
/// reservation answers `HistoryUnready` while the storage takes fills. Once the readiness reads `Loading`, as an
/// attach gate's pass leaves it, the word refuses fills `Bootstrapping`, which is what the claim behind the
/// reservation returns, and the reservation answers `Ok` and leaves the fill to that refusal.
#[test]
fn a_reservation_on_a_storage_still_coming_up_leaves_the_fill_to_its_bootstrapping_refusal() {
    use super::FillReserveError::HistoryUnready;
    use super::reserve::ReserveError;
    let s = storage(4, &index_config(&[4], (1, 1), 2));
    s.with_suffix(|log| log.require()).unwrap();
    assert_eq!(
        s.admits_fill_record(1),
        Err(HistoryUnready),
        "premise: the answer of a storage that takes fills"
    );
    assert_eq!(
        (
            super::store_tests::start_loading(&s),
            s.readiness.fill_refusal()
        ),
        (
            Ok(super::Readiness::Loading),
            Some(ReserveError::Bootstrapping)
        ),
        "premise: a storage that is coming up"
    );
    assert_eq!(s.admits_fill_record(1), Ok(()));
}
