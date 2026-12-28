//! Terminal-generation retirement of a records slot through each removal
//! path: a slot started at `u64::MAX - 1` is removed, reused at `u64::MAX`
//! and removed again by `remove`, `take` or `drop_with`, after which it
//! retires. Each old handle stays stale, the retired slot stays empty, and
//! after each step the census of live, free and retired slots equals its
//! expected values. Each successful removal drops or returns its value
//! once, and `drop_with` reads it once.
//!
//! The array's two constructors build one array: the fallible one's reads
//! as the infallible one's in every field, and under a refused reservation
//! it returns the refusal and keeps nothing.
//!
//! A slot freed by `release` keeps its record: lookups and removals read
//! the slot as free, and `reuse` returns the retained record.

use std::cell::Cell;
use std::rc::Rc;

use super::records::Records;

/// A value that counts its drops in a shared cell.
struct Counted(Rc<Cell<u32>>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.set(self.0.get() + 1);
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Removal {
    Remove,
    Take,
    DropWith,
}

/// Removes the record `(slot, generation)` names through `removal`,
/// returning whether a record left, the drops during the call and the
/// `drop_with` reader's calls.
fn removed(
    records: &mut Records<Counted>,
    removal: Removal,
    (slot, generation): (u32, u64),
    drops: &Rc<Cell<u32>>,
) -> (bool, u32, u32) {
    let (before, calls) = (drops.get(), Cell::new(0));
    let left = match removal {
        Removal::Remove => {
            let held = records.get(slot, generation).is_some();
            records.remove(slot);
            held
        }
        Removal::Take => records.take(slot, generation).is_some(),
        Removal::DropWith => records
            .drop_with(slot, generation, |_| calls.set(calls.get() + 1))
            .is_some(),
    };
    (left, drops.get() - before, calls.get())
}

/// The live, free and retired slot counts.
fn census(records: &Records<Counted>) -> (u32, u32, u32) {
    let free = records.len() - records.live() - records.retired();
    (records.live(), free, records.retired())
}

/// Each removal path retires the terminal slot, leaves every old handle
/// stale and keeps the census at its expected values. Each successful
/// removal drops or returns its value once, and `drop_with` calls its
/// reader once.
#[test]
fn ib_record_generation_exhaustion_each_removal_path_retires_the_terminal_slot() {
    for removal in [Removal::Remove, Removal::Take, Removal::DropWith] {
        let drops = Rc::new(Cell::new(0));
        let mut records = Records::new(2);
        records.start_slot_at(0, u64::MAX - 1);
        // Slot 0 is the free list's last entry, so the next insert takes it.
        let first = records
            .insert(Counted(Rc::clone(&drops)))
            .ok()
            .expect("a free slot");
        assert_eq!(first, (0, u64::MAX - 1));
        assert_eq!(census(&records), (1, 1, 0));
        let (left, dropped, calls) = removed(&mut records, removal, first, &drops);
        assert!(left, "{removal:?}");
        assert_eq!(
            (dropped, calls),
            match removal {
                Removal::Remove => (1, 0),
                Removal::Take => (1, 0),
                Removal::DropWith => (1, 1),
            },
            "{removal:?}: one drop, one read"
        );
        assert_eq!(census(&records), (0, 2, 0), "{removal:?}");
        let second = records
            .insert(Counted(Rc::clone(&drops)))
            .ok()
            .expect("a free slot");
        assert_eq!(
            second,
            (0, u64::MAX),
            "{removal:?}: reused at the last generation"
        );
        assert_eq!(census(&records), (1, 1, 0), "{removal:?}: reused");
        assert!(
            records.get(first.0, first.1).is_none(),
            "{removal:?}: the old handle"
        );
        let (left, _, _) = removed(&mut records, Removal::Take, first, &drops);
        assert!(
            !left && records.get(second.0, second.1).is_some(),
            "{removal:?}"
        );
        let (left, _, calls) = removed(&mut records, Removal::DropWith, first, &drops);
        assert!(!left && calls == 0 && records.get(second.0, second.1).is_some());
        assert_eq!(
            census(&records),
            (1, 1, 0),
            "{removal:?}: stale calls change nothing"
        );
        let (left, dropped, calls) = removed(&mut records, removal, second, &drops);
        assert!(left && dropped == 1, "{removal:?}");
        assert_eq!(
            calls,
            u32::from(removal == Removal::DropWith),
            "{removal:?}"
        );
        assert_eq!(census(&records), (0, 1, 1), "{removal:?}: the slot retires");
        // Repeated removal of the emptied slot returns `(false, 0, 0)` and
        // keeps one free and one retired slot.
        for again in [Removal::Remove, Removal::Take, Removal::DropWith] {
            assert_eq!(
                removed(&mut records, again, second, &drops),
                (false, 0, 0),
                "{removal:?} then {again:?}"
            );
            assert_eq!(census(&records), (0, 1, 1), "{removal:?} then {again:?}");
        }
        // The retired slot stays empty: slot 1 takes the next insert, and
        // the insert after it hands its value back.
        let other = records
            .insert(Counted(Rc::clone(&drops)))
            .ok()
            .expect("slot 1");
        assert_eq!(other.0, 1);
        assert!(
            records.insert(Counted(Rc::clone(&drops))).is_err(),
            "{removal:?}"
        );
        for handle in [first, second] {
            assert!(records.get(handle.0, handle.1).is_none(), "{removal:?}");
        }
        assert_eq!(records.generation_of(0), None);
        assert_eq!(census(&records), (1, 0, 1), "{removal:?}");
    }
}

/// Slot-only `remove` drops whatever record occupies the slot, the
/// replacement included, while a stale `take` or `drop_with` keeps it.
#[test]
fn ib_record_generation_exhaustion_slot_only_remove_takes_the_replacement() {
    let drops = Rc::new(Cell::new(0));
    let mut records = Records::new(1);
    records.start_slot_at(0, u64::MAX - 1);
    let first = records
        .insert(Counted(Rc::clone(&drops)))
        .ok()
        .expect("a free slot");
    assert!(records.take(first.0, first.1).is_some());
    let second = records
        .insert(Counted(Rc::clone(&drops)))
        .ok()
        .expect("a free slot");
    assert!(records.take(first.0, first.1).is_none());
    assert!(records.drop_with(first.0, first.1, |_| ()).is_none());
    assert_eq!((records.live(), drops.get()), (1, 1));
    records.remove(second.0);
    assert_eq!((records.live(), records.retired(), drops.get()), (0, 1, 2));
}

/// Lookups and removals treat a released slot as free. `reuse` returns the retained record as the `release` callback left it. Releasing a slot at `u64::MAX` retires the slot and retains its record until `Records` drops.
#[test]
fn a_released_slot_reads_free_and_hands_its_record_to_its_next_use() {
    let drops = Rc::new(Cell::new(0));
    let mut records = Records::new(1);
    records.start_slot_at(0, u64::MAX - 1);
    let first = {
        let (slot, generation, record) = records
            .reuse(|| (Counted(Rc::clone(&drops)), 0))
            .expect("a free slot");
        assert_eq!(record.1, 0, "a slot's first record is the vacant one");
        record.1 = 7;
        (slot, generation)
    };
    assert_eq!(first, (0, u64::MAX - 1));
    assert_eq!(records.get(0, u64::MAX - 1).map(|record| record.1), Some(7));
    records.release(0, |record| record.1 = 1);
    let free = |records: &mut Records<(Counted, u32)>| {
        let read = [u64::MAX - 1, u64::MAX].map(|generation| {
            records.get(0, generation).is_some()
                || records.get_mut(0, generation).is_some()
                || records.take(0, generation).is_some()
                || records.drop_with(0, generation, |_| ()).is_some()
        });
        records.remove(0);
        records.release(0, |record| record.1 = 9);
        read == [false; 2]
            && records.slot(0).is_none()
            && records.slot_mut(0).is_none()
            && records.generation_of(0).is_none()
    };
    assert!(free(&mut records), "a released slot reads as free");
    assert_eq!((records.live(), records.retired(), drops.get()), (0, 0, 0));
    let second = {
        let (slot, generation, record) = records.reuse(|| unreachable!()).expect("a free slot");
        assert_eq!(record.1, 1, "the record as its release cleared it");
        (slot, generation)
    };
    assert_eq!(second, (0, u64::MAX), "reused at the last generation");
    assert_eq!(records.live(), 1);
    records.release(0, |record| record.1 = 2);
    assert!(free(&mut records), "a retired slot reads as free");
    assert_eq!((records.live(), records.retired(), drops.get()), (0, 1, 0));
    assert!(records.reuse(|| unreachable!()).is_none());
    drop(records);
    assert_eq!(drops.get(), 1, "the array drops the record it kept");
}

/// `insert` into a released slot drops the record the slot kept and stores its own.
#[test]
fn an_insert_replaces_the_record_a_released_slot_kept() {
    let drops = Rc::new(Cell::new(0));
    let mut records = Records::new(1);
    assert!(records.reuse(|| Counted(Rc::clone(&drops))).is_some());
    records.release(0, |_| ());
    assert_eq!((records.live(), drops.get()), (0, 0), "released and kept");
    let inserted = records.insert(Counted(Rc::clone(&drops))).ok();
    assert_eq!(
        (inserted, records.live(), drops.get()),
        (Some((0, 1)), 1, 1)
    );
}

/// The fallible constructor builds the array the infallible one builds:
/// for each count and limit the two read alike in every field by the test
/// build's `Debug`, which names each field and the free list's capacity.
/// By hand: the free list has room for exactly its slots, so no insertion
/// or removal grows it, and the insertions land on slot 0 upward at
/// generation 0 until the array is full.
///
/// The case rejects a fallible constructor that fills its free list in
/// another order, starts a slot at another generation or reserves another
/// capacity than the collecting constructor ends with.
#[test]
fn the_fallible_constructor_builds_the_array_the_infallible_one_builds() {
    for (count, limit) in [(0, 0), (1, 0), (5, 3), (5, u64::MAX)] {
        let collected = Records::<u8>::with_generation_limit(count, limit);
        let reserved = Records::<u8>::try_with_generation_limit(count, limit);
        let mut reserved = reserved.expect("the allocator gives the array its room");
        let read = format!("{reserved:?}");
        assert_eq!(read, format!("{collected:?}"), "{count} slots");
        assert!(
            read.contains(&format!("free_capacity: {count},")),
            "{count} slots: {read}"
        );
        for slot in 0..count {
            assert_eq!(reserved.insert(7).ok(), Some((slot, 0)), "{count} slots");
        }
        assert!(reserved.insert(7).is_err(), "{count} slots");
    }
}

/// Under the allocator's scripted refusal of the thread's next allocation,
/// the fallible constructor returns the refusal, which fired once, and
/// the thread's live bytes stand as they stood: nothing of the array is
/// kept. The same call with no refusal then gives the array. The scripted
/// refusal stands in a test build with debug assertions alone.
///
/// The case rejects a fallible constructor whose reservation aborts where
/// the allocator refuses, as the collecting constructor's does: the
/// process ends inside the case.
#[cfg(debug_assertions)]
#[test]
fn a_refused_reservation_comes_back_from_the_fallible_constructor_with_nothing_kept() {
    let (fired, live) = (
        crate::instrument::refusals(),
        crate::instrument::live_bytes(),
    );
    crate::instrument::refuse_next();
    let refused = Records::<u8>::try_with_generation_limit(4, 0);
    let fired = crate::instrument::refusals() - fired;
    assert!(refused.is_err(), "a refused reservation gives no array");
    assert_eq!(fired, 1, "the refusal met the constructor's reservation");
    drop(refused);
    assert_eq!(crate::instrument::live_bytes(), live, "nothing is kept");
    let mut built = Records::<u8>::try_with_generation_limit(4, 0).expect("no refusal");
    assert_eq!(built.insert(7).ok(), Some((0, 0)));
}
