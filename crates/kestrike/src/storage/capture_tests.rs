//! Tests of `Storage::capture_visit`: batch bounds, agreement with single-slot visits, a panicking sink, and extent words across members.

use super::gate::GateError;
use super::publish_tests::{TRIES, budget, completed, index_config, key, storage};
use super::recovery::checkpoint::{Counted, Cut};
use super::{CaptureError, EngineBudget, SideMark, Unvisited};

/// These tests expect pass 1 refusals to carry `SideMark::Clear`.
fn refused(error: CaptureError) -> Result<usize, Unvisited> {
    Err(Unvisited {
        error,
        side_list: SideMark::Clear,
    })
}

fn finish(s: &super::owner::Storage<super::test_platform::TestPlatform>) {
    s.pool().capture_lock().unwrap().finish();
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

/// Makes `publication` from a destructor, of a thread that unwinds from another panic where `unwinding`, and returns how it ended. The destructor keeps the publication's panic for the caller to assert: a panic out of it would abort an unwinding thread.
pub(super) fn from_a_destructor<'a>(
    unwinding: bool,
    publication: Box<dyn FnOnce() + 'a>,
) -> std::thread::Result<()> {
    use std::{cell::Cell, panic::AssertUnwindSafe, panic::catch_unwind, thread};
    struct PublishesOnDrop<'a>(
        Option<Box<dyn FnOnce() + 'a>>,
        &'a Cell<Option<thread::Result<()>>>,
    );
    impl Drop for PublishesOnDrop<'_> {
        fn drop(&mut self) {
            let publish = self.0.take().unwrap();
            self.1.set(Some(catch_unwind(AssertUnwindSafe(publish))));
        }
    }
    let ended = Cell::new(None);
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let publisher = PublishesOnDrop(Some(publication), &ended);
        if unwinding {
            panic!("an unrelated panic with a live publisher");
        }
        drop(publisher);
    }));
    assert_eq!(outcome.is_err(), unwinding, "premise");
    ended.take().unwrap()
}

/// The text of the panic that `ended` a publication. Panics with `row` where the publication returned.
pub(super) fn panicked(row: &str, ended: std::thread::Result<()>) -> String {
    let panic = ended.expect_err(row);
    super::attempt_tests::refusal(|| std::panic::resume_unwind(panic))
}

/// Under the capture mutex a publication hands over the incumbent's saved entry if a pass in flight still needs it, the incumbent, if the key has one, leaves the membership, the candidate joins it, and the index store and the commit follow. A panic between the first of these and the last leaves the change part way, so no capture starts behind it, in a plain call and in a publication made by a destructor of an unwinding thread, whose mutex guard would release unpoisoned on drop. The log of a recorded fill is closed behind the panic, ahead of any later taker of the mutex. A capture starts right ahead of each planted panic, and ends there unless the row hands an entry over to it. That row's pass, still in flight, would refuse the later start by itself, as `InFlight`, so the case asserts the refusal `Poisoned`, which a poisoned capture alone gives.
///
/// A fill panics at four points of its change: at the hand-over, in `capture_rows` as the incumbent leaves, between the index store and the commit, and in the commit as the shard's counters move. The first and the last are overflows of a count the case plants, so their rows run only where this build checks an addition for overflow, and the case makes one to find out. The publication of test builds panics in `capture_rows` alone, as the incumbent leaves or as the candidate joins, so the case does not see its guard disarmed between the join and the commit.
#[test]
fn a_panic_in_a_publication_s_membership_change_poisons_captures_even_during_unwinding() {
    use super::attempt_tests::shard_control;
    use super::held::DIRECT_UNITS;
    use super::publication::{CUT, Cut};
    use super::publication_tests::{DEADLINE, drain, filled, publish, ready_with};
    use super::recovery::checkpoint::COUNTED;
    use super::volume_fixture::{Device, arena_with};
    use std::sync::atomic::Ordering::Relaxed;
    #[derive(Clone, Copy, PartialEq)]
    enum By {
        Fill,
        RecordedFill,
        Publish,
        Replace,
    }
    #[derive(Clone, Copy, PartialEq)]
    enum At {
        HandOver,
        Locator,
        Stores,
        Counters,
    }
    let (held, vacant) = (key(1), key(2));
    let rows = [
        ("fill, hand-over", By::Fill, held, At::HandOver),
        ("fill, incumbent leaves", By::Fill, held, At::Locator),
        ("fill, ahead of the commit", By::Fill, held, At::Stores),
        ("fill of a vacant key", By::Fill, vacant, At::Stores),
        ("fill, in the commit", By::Fill, vacant, At::Counters),
        ("recorded fill", By::RecordedFill, held, At::Stores),
        ("replace, incumbent leaves", By::Replace, held, At::Locator),
        ("replace of a vacant key", By::Replace, vacant, At::Locator),
        ("publish of a vacant key", By::Publish, vacant, At::Locator),
    ];
    let checks_overflow = std::panic::catch_unwind(|| std::hint::black_box(u64::MAX) + 1).is_err();
    let mut usable = Vec::new();
    for (row, by, published, at) in rows {
        let text = match at {
            At::Locator => "a member's locator names neither an extent nor a sequence",
            At::Stores => "publication cut at MidStores",
            At::HandOver | At::Counters if !checks_overflow => continue,
            At::HandOver | At::Counters => "attempt to add with overflow",
        };
        let fills = matches!(by, By::Fill | By::RecordedFill);
        for unwinding in [false, true] {
            let s = ready_with(4, 16, 8);
            let buffers = arena_with(4, 5);
            let mut dev = Device::new(&s, &buffers);
            if by == By::RecordedFill {
                open_suffix(&s, 4);
            }
            let member = publish(&s, &mut dev, &held, &[1; 20]).unwrap();
            drain(&s);
            let mut moved = member.id();
            let publication: Box<dyn FnOnce() + '_> = if fills {
                let fill = filled(&s, &mut dev, &published, &[2; 20]);
                let volume = &mut dev.volume;
                Box::new(move || drop(fill.publish(volume, DEADLINE, TRIES, &mut budget())))
            } else {
                let owner = completed(&s, published);
                if published == vacant {
                    moved = owner.id();
                }
                Box::new(move || match by {
                    By::Publish => drop(owner.publish(TRIES, &mut budget())),
                    _ => drop(owner.replace(TRIES, &mut budget())),
                })
            };
            super::lookup_tests::ticks(&s, &[Some(1)]);
            s.start_capture(8, true, 8).expect(row);
            if at != At::HandOver {
                finish(&s);
            }
            let record = &s.pool().records()[moved.slot_index()];
            let intact = record.locator();
            let visible = &shard_control(&s).visible;
            let counted = visible.load(Relaxed);
            match at {
                At::HandOver => COUNTED.set(u64::MAX),
                At::Locator => {
                    let neither = super::ExtentLocator::new(intact.start_unit(), DIRECT_UNITS + 1);
                    record.set_locator(neither.unwrap());
                }
                At::Stores => CUT.set(Some(Cut::MidStores)),
                At::Counters => visible.store(usize::MAX, Relaxed),
            }
            // A panic in the publication of test builds abandons its owner. Under this hold the owner parks its slot; a retirement would read the planted locator and panic out of the owner's destructor.
            let _gate = (!fills).then(|| s.pool().lock().unwrap());
            let ended = from_a_destructor(unwinding, publication);
            record.set_locator(intact);
            visible.store(counted, Relaxed);
            COUNTED.set(0);
            assert_eq!(panicked(row, ended), text, "premise: {row}");
            let started = s.start_capture(8, true, 8);
            let open = (s.pool().capture_membership_lock().unwrap())
                .suffix
                .is_open();
            if (started, open) != (Err(CaptureError::Poisoned), false) {
                usable.push((row, unwinding, started, open));
            }
        }
    }
    assert_eq!(
        usable,
        [],
        "(row, unwinding, start, open log) of each capture that a publication's panic left usable"
    );
}

/// The INSERT of a one-extent object that no fill of these cases publishes.
fn another_insert() -> super::recovery::delta::Record {
    super::recovery::delta::Record::Insert(super::recovery::delta_tests::wide(1, 100, 1))
}

/// Opens the required suffix log of `s` with a queue of `queue_blocks` sealed blocks and four reserved ones. No flush comes due and no block stalls.
fn open_suffix(s: &super::owner::Storage<super::test_platform::TestPlatform>, queue_blocks: usize) {
    use super::recovery::delta_tests::{SESSION, shard};
    use crate::failover::records::{FIRST_SLOT_UNIT, Layout, Suffix};
    let limits = super::recovery::suffix::SuffixLimits {
        flush_ns: u32::MAX,
        queue_blocks,
        oldest_ns: 1 << 50,
        uncertified: 3,
        rest_ns: 50_000_000,
    };
    let layout = Layout {
        units: FIRST_SLOT_UNIT + 6,
        slots: 0,
        slot_units: 0,
        entries: 64,
    };
    let own = Suffix {
        session: SESSION,
        start: 0,
        certified: 0,
        end: 4,
    };
    let identity = (crate::storage::record::Crc32c::detect(), shard());
    let opened = s.with_suffix(|log| log.open(identity, (limits, &layout), own, 0));
    assert_eq!(opened, Ok(true), "premise: the log opens");
}

/// Under a required suffix log a fill appends its record ahead of its first membership word. A panic between the two leaves a record of an object that no lookup finds, so no capture starts behind it and the log is closed behind it, ahead of any later taker of the mutex, in a plain call and in a fill published by a destructor of an unwinding thread.
///
/// The panic is the append's own check that the pool's published due time is the log's, which reads the words behind the log's record. The first fill opens a block and publishes its due time; the case then changes the word, and the second fill's record joins the open block and publishes none. The check stands in a build with debug assertions, and so does the case.
#[cfg(debug_assertions)]
#[test]
fn a_panic_behind_a_fill_s_append_poisons_captures_and_closes_the_log_even_during_unwinding() {
    use super::publication_tests::{DEADLINE, filled, publish, ready_with};
    use super::volume_fixture::{Device, arena_with};
    use std::sync::atomic::Ordering::Relaxed;
    for unwinding in [false, true] {
        let s = ready_with(4, 16, 8);
        let buffers = arena_with(4, 5);
        let mut dev = Device::new(&s, &buffers);
        open_suffix(&s, 4);
        s.start_capture(8, true, 8).unwrap();
        finish(&s);
        drop(publish(&s, &mut dev, &key(1), &[1; 20]).unwrap());
        let fill = filled(&s, &mut dev, &key(2), &[2; 20]);
        let volume = &mut dev.volume;
        let pool = s.pool();
        assert!(pool.capture_lock().is_ok(), "premise: a usable capture");
        let members = || (pool.insert_step.load(Relaxed), pool.eligible.load(Relaxed));
        let before = members();
        let next = s.with_suffix(|log| log.next_seq()).unwrap();
        pool.suffix_due.store(u64::MAX, Relaxed);
        let ended = from_a_destructor(
            unwinding,
            Box::new(move || drop(fill.publish(volume, DEADLINE, TRIES, &mut budget()))),
        );
        assert_eq!(
            (panicked("the fill", ended).as_str(), members()),
            (
                "a record that changes a published word publishes it",
                before
            ),
            "premise: the fill panics behind its append and ahead of its first membership word"
        );
        let started = s.start_capture(8, true, 8);
        let left = pool.capture_membership_lock().unwrap();
        assert_eq!(
            (started, left.suffix.is_open(), left.suffix.next_seq()),
            (Err(CaptureError::Poisoned), false, next + 1),
            "(start, open log, next record's number), unwinding={unwinding}"
        );
    }
}

/// A fill whose record the suffix log refuses leaves the capture usable: the next capture starts, and the log takes a record once its queue drains. The case reads neither the capture's members nor the log's records. The queue holds one sealed block that no writer took, which the log reads at the append itself.
#[test]
fn a_fill_whose_append_is_refused_leaves_captures_usable() {
    use super::publication_tests::{DEADLINE, filled, publish, ready_with};
    use super::recovery::{delta::UNIT_LEN, suffix::SuffixRefusal};
    use super::volume_fixture::{Device, arena_with};
    use super::{FillPublishError, SuffixShort};
    let s = ready_with(4, 16, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&s, &buffers);
    open_suffix(&s, 1);
    drop(publish(&s, &mut dev, &key(1), &[1; 20]).unwrap());
    let fill = filled(&s, &mut dev, &key(2), &[2; 20]);
    let full = s.with_suffix(|log| {
        let sealed = log.seal_cut();
        (sealed, log.append(1, &another_insert()))
    });
    assert_eq!(
        full,
        Ok((1, Err(SuffixRefusal::Queue))),
        "premise: the append refuses a full queue"
    );
    let refused = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut budget());
    assert_eq!(
        refused.err(),
        Some(FillPublishError::History(SuffixShort::Room))
    );
    assert_eq!(s.start_capture(8, true, 8), Ok(1));
    finish(&s);
    let appended = s.with_suffix(|log| {
        let mut unit = Box::new([0; UNIT_LEN]);
        while let Some(lsn) = log.take(&mut unit) {
            log.written(lsn);
        }
        log.append(2, &another_insert()).is_ok()
    });
    assert_eq!(appended, Ok(true), "the log stays open");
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
        rest_ns: 50_000_000,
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
        (1, (u32::MAX, 1 << 50), Refusal::Queue),
        (4, (5, 10), Refusal::Stalled),
    ] {
        let s = storage(16, &index_config(&[16], (1, 1), 2));
        let limits = SuffixLimits {
            flush_ns,
            queue_blocks,
            oldest_ns,
            uncertified: 3,
            rest_ns: 50_000_000,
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
        flush_ns: u32::MAX,
        queue_blocks: 4,
        oldest_ns: 1 << 50,
        uncertified: 3,
        rest_ns: 50_000_000,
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

#[test]
fn a_prepare_s_read_answers_a_withdrawn_or_closed_storage_ahead_of_the_journal_s_room() {
    use super::FillReserveError::{Closed, Withdrawn};
    use super::SuffixShort::Unopened;
    let required = || {
        let s = storage(4, &index_config(&[4], (1, 1), 2));
        s.with_suffix(|log| log.require()).unwrap();
        s
    };
    let s = required();
    assert_eq!(
        (s.admits_prepare(1, 1), s.closed_to_fills()),
        (Ok(Err(Unopened)), None),
        "a storage that takes fills: the PUT waits for the log's open"
    );
    assert_eq!(
        super::store_tests::start_loading(&s),
        Ok(super::Readiness::Loading),
        "premise: a storage that is coming up"
    );
    assert_eq!(
        (s.admits_prepare(1, 1), s.closed_to_fills()),
        (Ok(Err(Unopened)), None),
        "a storage still coming up: the PUT waits for the log's open, as its load ends the refusal"
    );
    assert_eq!(s.withdraw(), super::Readiness::Withheld);
    assert_eq!(
        (s.admits_prepare(1, 1), s.closed_to_fills()),
        (Err(Closed), Some(Closed)),
        "a storage that withdrew"
    );
    let s = required();
    s.readiness
        .set_authority(crate::failover::serving::State::Withdrawn, 1);
    assert_eq!(
        (s.admits_prepare(1, 1), s.closed_to_fills()),
        (Err(Withdrawn), Some(Withdrawn)),
        "a storage whose authority withdrew"
    );
    let s = required();
    s.close();
    assert_eq!(
        (s.admits_prepare(1, 1), s.closed_to_fills()),
        (Err(Closed), Some(Closed)),
        "a storage that closed admission"
    );
}
#[test]
fn a_pass_emits_each_entry_s_tail_without_the_four_bits_above_it() {
    use super::tables::TAIL_BITS;
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    let ids: Vec<_> = (0..10)
        .map(|n| completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap())
        .collect();
    let pass = |number| {
        s.start_capture(16, true, 16).unwrap();
        let mut entries = Vec::new();
        while s
            .capture_visit(number, 5, |entry| entries.push(entry.clone()))
            .unwrap()
            > 0
        {}
        finish(&s);
        entries
    };
    let before = pass(1);
    let live = s.live_pool().unwrap();
    let mut access = live.lock().unwrap();
    for id in &ids {
        access.tables().tails[id.slot_index()] |= !TAIL_BITS;
    }
    access.release();
    let after = pass(2);
    assert!(
        before.len() == 10 && before.iter().all(|entry| entry.tail & !TAIL_BITS == 0),
        "premise: ten entries whose tails lie within twelve bits"
    );
    assert_eq!(
        after, before,
        "each resident's tails entry carries its four high bits set, and the pass emits the tails it \
         emitted before. The wrong form copies the entry whole, so a checkpoint would carry a clearing's \
         stamp into the next tenure as a tail of 61,440 bytes or more"
    );
}

/// The members of one extent that a chunk of a cut holds.
const CHUNK_MEMBERS: usize = 744;

/// What `cut` holds: each chunk's words with the words that it has room for in all, the members, their count of rows,
/// and whether one of them has a tail unit.
type Holds = (Vec<(Vec<u64>, usize)>, usize, Counted, bool);

fn holds(cut: &Cut) -> Holds {
    let chunks = (cut.packed().into_iter())
        .map(|(words, room)| (words.to_vec(), room))
        .collect();
    (chunks, cut.len(), cut.counted(), cut.placed())
}

/// A cut that holds `members` members of one extent.
fn cut_of(members: usize) -> Cut {
    let mut cut = Cut::new();
    let member = super::CaptureEntry {
        extents: vec![9],
        ..Default::default()
    };
    for _ in 0..members {
        (cut.push(&member, &EngineBudget::unlimited())).expect("an unlimited budget");
    }
    cut
}

/// The step of the member inserted last.
fn last_step(s: &super::owner::Storage<super::test_platform::TestPlatform>) -> u64 {
    (s.pool().insert_step).load(std::sync::atomic::Ordering::Relaxed)
}

/// Walks the snapshot at `t0` in batches of `batch` slots behind `before` members: by `capture_pack`, or by
/// `capture_walk` with each entry pushed. Returns what the cut holds and the slots of each call.
fn walked(
    s: &super::owner::Storage<super::test_platform::TestPlatform>,
    (t0, before, batch): (u64, usize, usize),
    packs: bool,
) -> (Holds, Vec<usize>) {
    let slots = s.pool().records().len();
    let counter = s.start_capture(slots, true, slots).unwrap();
    s.pool().capture_lock().unwrap().step_at(t0);
    let free = EngineBudget::unlimited();
    let (mut cut, mut visits) = (cut_of(before), Vec::new());
    while visits.last() != Some(&0) {
        let visited = match packs {
            true => s.capture_pack(counter, batch, &mut cut, &free),
            false => s.capture_walk(counter, batch, |entry, captured| {
                cut.push_captured(entry, captured, &free).unwrap();
            }),
        };
        visits.push(visited.unwrap());
    }
    finish(s);
    (holds(&cut), visits)
}

/// Both walks of one snapshot hold the same words in the same chunks and take the same slots a call. Returns what
/// they hold and those slots.
#[track_caller]
fn walked_alike(
    s: &super::owner::Storage<super::test_platform::TestPlatform>,
    asked: (u64, usize, usize),
) -> (Holds, Vec<usize>) {
    let (packed, pushed) = (walked(s, asked, true), walked(s, asked, false));
    assert!(
        packed == pushed,
        "{asked:?}: packed {packed:?}, pushed {pushed:?}"
    );
    packed
}

/// Members on both sides of the snapshot's step and at it, empty slots between them, a member in the tables' last
/// slot, read marks, and tails of each form: a whole unit, one longer than a row, a short one without a row, one with
/// a row that has no unit yet, and one with a row and its unit. Every other field differs from member to member and
/// from field to field. Each member of the snapshot packs into the eleven words that the case lays down from those
/// fields, in slot order.
#[test]
fn a_packed_member_has_the_words_of_its_entry() {
    use super::publish_tests::{PAGE, storage_config, storage_from};
    use super::tail_page::TailPlace;
    use super::word::VISITED;
    use std::sync::atomic::Ordering::Relaxed;
    const ROW: u16 = 50;
    const T0: u64 = 100;
    let mut config = storage_config(24);
    config.volume.shared_tails = true;
    let platform = super::test_platform::TestPlatform::heap(PAGE);
    let s = storage_from(&config, &index_config(&[24], (1, 1), 2), platform);
    let pool = s.pool();
    let ids: Vec<_> = (0..24)
        .map(|n| completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap())
        .collect();
    let (gone, younger) = ([2, 9, 10, 20], [4, 13, 16]);
    for n in gone {
        let id = ids[usize::from(n)];
        s.remove(&key(n), id, TRIES, &mut budget()).unwrap();
        assert_eq!(pool.steps()[id.slot_index()].load(Relaxed), 0);
    }
    let mut expected = Vec::new();
    for (n, id) in (0..24_u8).zip(&ids).filter(|(n, _)| !gone.contains(n)) {
        let (slot, wide) = (id.slot_index(), u64::from(n));
        let full: [u8; 32] = std::array::from_fn(|at| n ^ (at as u8).wrapping_mul(37));
        let (deadline_ns, lifetime_ms) = ((300 + wide) << 32 | 400, 500 + u32::from(n));
        let (session, version) = ((600 + wide) << 32 | 700, (800 + wide) << 32 | 900);
        pool.steps()[slot].store(0, Relaxed);
        let mut access = pool.lock().unwrap();
        let mut tables = access.tables();
        let expiry = super::portable::PortableExpiry {
            deadline_ns,
            lifetime_ms,
        };
        let naming = super::tables::Naming { session, version };
        tables.bind_naming(slot, full, expiry, naming);
        let (stored, tail, unit) = match n % 5 {
            0 => (0, 0, 0),
            1 => (3_000, 3_000, 0),
            2 => (ROW, ROW, 0),
            3 => (ROW, super::IO_UNIT as u16 + ROW, 0),
            _ => (ROW, super::IO_UNIT as u16 + ROW, 1_000 + wide),
        };
        tables.tails[slot] = stored;
        access.release();
        if n % 5 >= 3 {
            pool.tail_places().begin(slot);
        }
        if let Some(place) = TailPlace::new(unit) {
            pool.tail_places().join(*id, place);
        }
        let read = n % 3 == 0;
        pool.edit_word(slot, |word| {
            word & !VISITED | if read { VISITED } else { 0 }
        });
        let taken = !younger.contains(&n);
        let step = match taken {
            true => T0 - wide,
            false => T0 + wide.div_ceil(5),
        };
        pool.steps()[slot].store(step, Relaxed);
        if taken {
            let mut words: Vec<u64> = (full.as_chunks().0.iter())
                .map(|word| u64::from_le_bytes(*word))
                .collect();
            words.extend([id.record_tag(), session, version, deadline_ns]);
            words.push(u64::from(lifetime_ms) | u64::from(tail) << 32);
            words.push(1 | unit << 24 | u64::from(read) << 63);
            words.push(pool.records()[slot].locator().bits());
            expected.push((slot, words));
        }
    }
    expected.sort();
    assert_eq!(expected.last().map(|(slot, _)| *slot), Some(23), "premise");
    let expected: Vec<u64> = (expected.into_iter().flat_map(|(_, words)| words)).collect();
    assert_eq!(expected.len(), 17 * 11, "premise: 24 members less seven");
    for batch in [24, 7, 1] {
        let ((chunks, members, counted, placed), _) = walked_alike(&s, (T0, 0, batch));
        assert_eq!((members, counted.rows, placed), (17, 17, true), "{batch}");
        let [(words, _)] = &chunks[..] else {
            panic!("17 members take one chunk");
        };
        assert_eq!(words, &expected, "{batch}");
    }
}

/// Twelve members behind a chunk with room for them, for some of them, and for none. The batch ends on the chunk's
/// last member or goes on in the next chunk. No chunk grows, no member is lost or split or comes twice, and a call
/// returns 0 behind the last slot alone.
#[test]
fn a_packed_batch_goes_on_in_the_next_chunk_where_the_chunk_in_use_ends() {
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    for n in 0..12 {
        completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap();
    }
    let t0 = last_step(&s);
    for over in [0, 1, 5, 11, 12] {
        let before = CHUNK_MEMBERS - 12 + over;
        for (batch, calls) in [(16, vec![16, 0]), (5, vec![5, 5, 5, 1, 0])] {
            let ((chunks, members, ..), visits) = walked_alike(&s, (t0, before, batch));
            let sizes: Vec<_> = (chunks.iter().map(|(words, _)| words.len() / 11)).collect();
            let rest = [over].into_iter().filter(|over| *over > 0);
            let whole: Vec<_> = [CHUNK_MEMBERS].into_iter().chain(rest).collect();
            assert_eq!((sizes, members), (whole, before + 12), "{over} over");
            assert!(chunks.iter().all(|(_, room)| *room == 8_192), "{over} over");
            assert_eq!(visits, calls, "{over} over");
        }
    }
}

/// A budget that holds one chunk, and a walk whose one batch is the pass's last. The member that needs another chunk
/// ends the copy: the cut keeps the members in front of it, as a push leaves it, and the pass is abandoned with its
/// cursor where the batch began, so neither its side list nor its proof can be taken for a whole walk's. A batch that
/// ends with the chunk and one of empty slots behind a full chunk need no other.
#[test]
fn a_packed_batch_ends_its_pass_at_the_chunk_that_its_budget_refuses() {
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    for n in 0..12 {
        completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap();
    }
    let t0 = last_step(&s);
    let budget = EngineBudget::new(cut_of(1).bytes());
    let (full, _) = walked(&s, (t0, CHUNK_MEMBERS - 12, 16), true);
    let tenure = (crate::net::ownership::Shard::new(1).unwrap(), 1);
    for before in [CHUNK_MEMBERS - 11, CHUNK_MEMBERS - 1, CHUNK_MEMBERS] {
        let mut cut = cut_of(before);
        let counter = s.start_capture(16, true, 16).unwrap();
        let packed = s.capture_pack(counter, 16, &mut cut, &budget);
        let case = format!("{before} members before");
        assert_eq!(packed, refused(CaptureError::Allocation), "{case}");
        let (chunks, members, counted, _) = holds(&cut);
        assert_eq!((chunks.len(), members), (1, CHUNK_MEMBERS), "{case}");
        assert_eq!(counted.rows, CHUNK_MEMBERS as u64, "{case}");
        let came = (CHUNK_MEMBERS - before) * 11;
        let (words, first) = (&chunks[0].0, 11 * (CHUNK_MEMBERS - 12));
        assert_eq!(words[11 * before..], full.0[0].0[first..first + came]);
        let abandoned = Some(CaptureError::Abandoned);
        assert_eq!(s.capture_saved(counter).err(), abandoned, "{case}");
        assert_eq!(s.cut_intact(tenure, counter).err(), abandoned, "{case}");
        let again = s.capture_pack(counter, 16, &mut cut, &EngineBudget::unlimited());
        assert_eq!(again, refused(CaptureError::Abandoned), "{case}");
        let walked = s.pool().capture_lock().unwrap().walked();
        assert_eq!(walked, (0, 16), "{case}");
        finish(&s);
    }
    let mut cut = cut_of(CHUNK_MEMBERS - 12);
    let counter = s.start_capture(16, true, 16).unwrap();
    assert_eq!(s.capture_pack(counter, 16, &mut cut, &budget), Ok(16));
    assert_eq!(s.capture_pack(counter, 16, &mut cut, &budget), Ok(0));
    finish(&s);
    let empty = storage(16, &index_config(&[16], (1, 1), 2));
    let counter = empty.start_capture(16, true, 16).unwrap();
    let packed = empty.capture_pack(counter, 16, &mut cut, &budget);
    assert_eq!((packed, cut.len()), (Ok(16), CHUNK_MEMBERS));
}

/// Under a required suffix log a fill copies its member into the capture's entry, which has room for an extent from
/// the fill ahead of it. A pass that a refused chunk ends leaves the entry that room: an allocator that refuses the
/// next allocation refuses neither the fill ahead of the pass nor the one behind it. The pass's start seals the log's
/// open block, so a record behind the start opens the block that the second fill's record joins.
#[cfg(debug_assertions)]
#[test]
fn a_fill_behind_a_refused_chunk_needs_no_allocation() {
    use super::publication_tests::{DEADLINE, filled, publish, ready_with};
    use super::volume_fixture::{Device, arena_with};
    use crate::instrument::{refusals, refuse_next};
    let s = ready_with(4, 16, 8);
    let buffers = arena_with(4, 5);
    let mut dev = Device::new(&s, &buffers);
    open_suffix(&s, 4);
    drop(publish(&s, &mut dev, &key(1), &[1; 20]).unwrap());
    for (n, behind) in [(2, false), (3, true)] {
        let fill = filled(&s, &mut dev, &key(n), &[2; 20]);
        if behind {
            let mut cut = cut_of(CHUNK_MEMBERS);
            let full = EngineBudget::new(cut.bytes());
            let counter = s.start_capture(8, true, 8).unwrap();
            let opens = s.with_suffix(|log| log.append(1, &another_insert()).is_ok());
            assert_eq!(opens, Ok(true), "premise: a record opens a block");
            let packed = s.capture_pack(counter, 8, &mut cut, &full);
            assert_eq!(packed, refused(CaptureError::Allocation), "premise");
        }
        let mut paid = budget();
        let before = refusals();
        refuse_next();
        let published = fill.publish(&mut dev.volume, DEADLINE, TRIES, &mut paid);
        let met = refusals() - before;
        assert_eq!((published.err(), met), (None, 0), "behind: {behind}");
    }
}

/// A reserved bit in the word of a batch's fourth member, and a locator of a sequence that the member does not own,
/// ahead of a cut with no chunk in use, whose first member comes by an entry, and of one whose chunk has room for
/// them all. Each panics `capture_pack`, which poisons the pool gate and the capture mutex, and no later pass starts.
#[test]
fn a_corrupt_member_of_a_packed_batch_poisons_the_gate_and_capture_serialization() {
    use super::word::RESERVED;
    let handle = super::held::Held::Sequence {
        block: super::blocks::Block(0),
        count: 2,
    };
    for (reserved, before) in [(true, 0), (true, 1), (false, 0), (false, 1)] {
        let s = storage(8, &index_config(&[8], (1, 1), 2));
        let ids: Vec<_> = (0..6)
            .map(|n| completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap())
            .collect();
        let slot = ids[3].slot_index();
        match reserved {
            true => (s.pool()).edit_word(slot, |word| word | RESERVED & RESERVED.wrapping_neg()),
            false => s.pool().records()[slot].set_locator(handle.locator()),
        }
        let counter = s.start_capture(8, true, 8).unwrap();
        let (mut cut, free) = (cut_of(before), EngineBudget::unlimited());
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            s.capture_pack(counter, 8, &mut cut, &free)
        }));
        let case = format!("reserved {reserved}, {before} before");
        assert!(caught.is_err(), "{case}");
        let poisoned = Some(GateError::Poisoned);
        assert_eq!(s.pool().capture_lock().err(), poisoned, "{case}");
        assert_eq!(s.pool().try_lock_quiet().err(), poisoned, "{case}");
        let again = s.capture_pack(counter, 8, &mut cut, &free);
        assert_eq!(again, refused(CaptureError::Poisoned), "{case}");
        let later = s.start_capture(8, true, 8);
        assert_eq!(later, Err(CaptureError::Poisoned), "{case}");
    }
}

/// Members of one extent on both sides of one that holds three, in a chunk with room for the whole batch, for the
/// first member alone, and for none.
#[test]
fn a_packed_batch_copies_a_member_of_a_sequence_with_each_of_its_extents() {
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
    let ids: Vec<_> = (0..3)
        .map(|n| completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap())
        .collect();
    let object = super::sequence_tests::published_sequence(&s, ids[1], 3);
    let extents: Vec<_> = object.extents.iter().map(|l| l.bits()).collect();
    let t0 = last_step(&s);
    for before in [0, CHUNK_MEMBERS - 1, CHUNK_MEMBERS] {
        for batch in [4, 1] {
            let ((chunks, members, counted, _), _) = walked_alike(&s, (t0, before, batch));
            assert_eq!((members, counted.rows), (before + 3, before as u64 + 5));
            let words: Vec<u64> = (chunks.iter().flat_map(|(words, _)| words.iter().copied()))
                .skip(11 * before)
                .collect();
            assert_eq!(words.len(), 11 + 13 + 11, "{before} members before");
            let at = (words.windows(3)).position(|three| three == &extents[..]);
            assert!(at.is_some(), "{before} members before: {words:?}");
        }
    }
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

/// A chunk that a batch of twelve members fills in part, to its end, or past it into the next. Each line of the chunk
/// from eight lines behind the batch's first member on, as far as its last member asks, is asked for ahead of its
/// stores; the line that the chunk ends in may be left out. No hint leaves the chunk, whose memory behind the end is
/// another's. Where a locked instruction waits for hints the walk asks for none.
#[test]
fn a_packed_batch_asks_for_its_chunk_s_lines_ahead_and_for_none_past_the_chunk() {
    use super::prefetch::{HINT_LOG, LINE, RMW_WAITS_FOR_HINTS};
    let s = storage(16, &index_config(&[16], (1, 1), 2));
    for n in 0..12 {
        completed(&s, key(n)).publish(TRIES, &mut budget()).unwrap();
    }
    for before in [1, CHUNK_MEMBERS - 12, CHUNK_MEMBERS - 5] {
        let counter = s.start_capture(16, true, 16).unwrap();
        let (mut cut, free) = (cut_of(before), EngineBudget::unlimited());
        HINT_LOG.with(|log| *log.borrow_mut() = Some(Vec::new()));
        let packed = s.capture_pack(counter, 16, &mut cut, &free);
        let log = HINT_LOG.with(|log| log.borrow_mut().take()).unwrap();
        finish(&s);
        assert_eq!(packed, Ok(16));
        let chunks: Vec<_> = (cut.packed().into_iter())
            .map(|(words, room)| (words.as_ptr().addr(), words.len() * 8, room * 8))
            .collect();
        let inside =
            |at: usize| (chunks.iter()).any(|(from, _, room)| (*from..from + room).contains(&at));
        assert!(
            log.iter().all(|(at, for_store)| *for_store && inside(*at)),
            "{before} before: {log:?} in {chunks:?}"
        );
        if RMW_WAITS_FOR_HINTS {
            assert_eq!(log, [], "{before} before");
            continue;
        }
        let asked: std::collections::BTreeSet<_> = log.iter().map(|(at, _)| at / LINE).collect();
        let (from, _, room) = chunks[0];
        let first = from + 8 * (11 * before + 64);
        let last = from + 8 * (11 * (before + 11) + 64);
        let whole = (from + room) / LINE - 1;
        for line in first / LINE..=(last / LINE).min(whole) {
            assert!(asked.contains(&line), "{before} before: line {line}");
        }
    }
}
