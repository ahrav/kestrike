//! The lane's tries of the capture mutex that a store step and a suffix open lose, over the suffix fixtures of
//! [`super`]. A try that finds the mutex held is counted once under its kind, and the step or the open goes on as
//! it does for any try that fails: behind such a try, an end the store committed stands above the log's until a
//! later step's apply lands, and an open whose try was lost leaves the log as it was for its repeat, which makes
//! each try again. A try over a free or a poisoned mutex counts nothing. In these histories each write of the
//! store commits and each appended block is written ahead of the step, so the next step with the mutex free
//! brings the log's ends to the store's.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::MutexGuard;

use super::super::sim_tests::{SUFFIX_LIMITS, predecessor_session, storage};
use super::{atomic, named, named_store};
use crate::failover::records::{ShardRecord, Suffix};
use crate::failover::retire::Target as Own;
use crate::storage::Storage;
use crate::storage::checkpoint::tests::{
    open_counting_under_refused_bounds as open_suffix_under_refused_bounds, published_over,
};
use crate::storage::checkpoint::{
    LostTries, SuffixBounds, SuffixDue, suffix_step_under_refused_bounds,
};
use crate::storage::publish_tests::key;
use crate::storage::recovery::Capture;
use crate::storage::recovery::capture_tests::drain;
use crate::storage::recovery::delta::{Cause, Identity, Record};
use crate::storage::recovery::suffix_tests::take;
use crate::storage::store::sim::{Hook, MemLog, Point, Shared, hooked};
use crate::storage::store::{Client, Key, Read};
use crate::storage::store_tests::{client, shard};
use crate::storage::test_platform::TestPlatform;

/// The capture mutex's guard a store hook took, until the case drops it.
type Held = Rc<RefCell<Option<MutexGuard<'static, Capture>>>>;

fn record() -> Key {
    Key::Shard(shard())
}

/// Reservations of two blocks, extended once the head lies within `margin` blocks of the reserved end.
fn bounds(margin: u64) -> SuffixBounds {
    SuffixBounds {
        limits: SUFFIX_LIMITS,
        step: 2,
        margin,
    }
}

/// A storage attached under the predecessor's session, leaked: a store hook's step borrows nothing shorter than
/// the program, and the hook of these cases takes the storage's capture mutex.
fn leaked() -> &'static Storage<TestPlatform> {
    Box::leak(Box::new(atomic(storage(1))))
}

/// A client over `records` whose store, when `hold` is set, takes `storage`'s capture mutex once the first write
/// of the shard record through it returned, and keeps the guard in the returned cell. The write's caller ran its
/// tries ahead of the write with the mutex free and runs each try behind it with the mutex held.
fn holding(
    records: &Shared,
    storage: &'static Storage<TestPlatform>,
    hold: bool,
) -> (Client<Hook, MemLog>, Held) {
    let held = Held::default();
    let cell = Rc::clone(&held);
    let store = hooked(records, record(), Point::AfterWrite, move || {
        if hold {
            let guard = (storage.pool().capture_lock()).expect("the mutex is free at the commit");
            *cell.borrow_mut() = Some(guard);
        }
    });
    let lane = Client::open(store, MemLog::default()).expect("a client over the hooked store");
    (lane, held)
}

/// Appends removal `n` to the log as a block of its own and lands that block's write, so the durable prefix
/// follows the head.
fn append(storage: &Storage<TestPlatform>, n: u8) {
    seal(storage, n);
    land(storage);
}

/// Appends removal `n` to the log as a sealed block of its own, whose write has yet to land.
fn seal(storage: &Storage<TestPlatform>, n: u8) {
    let remove = Record::Remove {
        identity: Identity {
            key: key(n),
            allocation: 1,
            session: predecessor_session().get(),
            version: 1,
        },
        cause: Cause::Evict,
    };
    let appended = storage.with_suffix(|log| {
        log.append(1, &remove).expect("the reservation admits it");
        log.seal_cut();
    });
    appended.expect("the capture mutex is free");
}

/// Lands the write of the log's oldest sealed block.
fn land(storage: &Storage<TestPlatform>) {
    let landed = storage.with_suffix(|log| {
        let (lsn, _) = take(log).expect("the sealed block");
        log.written(lsn);
    });
    landed.expect("the capture mutex is free");
}

/// The certified and the reserved end of `suffix`.
fn ends(suffix: Suffix) -> (u64, u64) {
    (suffix.certified, suffix.end)
}

/// The ends the log holds.
fn logged(storage: &Storage<TestPlatform>) -> (u64, u64) {
    ends(
        storage
            .with_suffix(|log| log.recorded())
            .expect("the capture mutex is free"),
    )
}

/// The ends `read` records for the tenure's suffix.
fn stored(read: &Read<ShardRecord>) -> (u64, u64) {
    let last = read.value().ancestry.as_slice().last();
    ends(*last.expect("the tenure's suffix"))
}

/// The writes a step applies to the log behind their commits.
#[derive(Debug, Clone, Copy)]
enum Applied {
    /// A certification alone: the reserved end stands `step` blocks past the head ahead of the step.
    Certified,
    /// A certification and an extension, both due in one step.
    CertifiedAndExtended,
    /// The continuation behind a Publish whose cut reached the reserved end.
    Continued,
}

/// What a step and the step after it leave.
struct Stepped {
    /// The step's counts of lost tries.
    lost: LostTries,
    /// The signals the step returned.
    due: Option<SuffixDue>,
    /// The ends the step's last committed read records.
    stored: (u64, u64),
    /// The log's ends behind the step.
    logged: (u64, u64),
    /// The next step's counts, the ends its read records and the log's ends behind it, with the mutex free.
    next: (LostTries, (u64, u64), (u64, u64)),
    /// The writes of the shard record that the next step committed.
    rewrites: usize,
    /// The pool's count of lost tries on the owner thread behind both steps.
    pool: usize,
}

/// Runs a step whose applies are `applied` and then a second step. When `hold` is set, the capture mutex is taken
/// once the first step's first write committed and held until that step returned, so each apply of the first step
/// finds it held; the second step runs with the mutex free.
fn step_behind_a_commit(applied: Applied, hold: bool) -> Stepped {
    let storage = leaked();
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(record()).unwrap();
    let own = Own::of(read.value());
    let bounds = match applied {
        Applied::Certified => bounds(0),
        Applied::CertifiedAndExtended => bounds(21),
        Applied::Continued => bounds(1),
    };
    let lost = &mut LostTries::default();
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (storage, &[]),
        bounds,
        lost,
    )
    .0
    .unwrap();
    assert!(opened, "{applied:?}: premise: the log opened");
    match applied {
        // Head 1 and durable 1 over the reservation [0, 2): the certified end 0 and the reserved end 2 are due.
        Applied::CertifiedAndExtended => append(storage, 1),
        // A step over head 1 with no durable block raises the reserved end to 3 alone. The block lands behind it, so
        // the certified end 0 is due and the reserved end is not.
        Applied::Certified => {
            seal(storage, 1);
            let raising = SuffixBounds {
                margin: 1,
                ..bounds
            };
            let raised = suffix_step_under_refused_bounds(
                &mut host,
                &mut possible,
                (read, own),
                storage,
                raising,
                lost,
            );
            raised.0.expect("the store commits the reserved end");
            assert_eq!(
                logged(storage),
                (0, 3),
                "{applied:?}: premise: the reserved end alone rose"
            );
            land(storage);
        }
        // A Publish whose cut reached the reserved end 2 drops the tenure's suffix from the record.
        Applied::Continued => {
            append(storage, 1);
            append(storage, 2);
            let session = predecessor_session().get();
            let counter = storage.start_capture(1024, true, 1024).unwrap();
            let entries = drain(storage);
            let proof = storage.cut_intact((shard(), session), counter).unwrap();
            let cut = (&proof, storage.capture_epoch());
            let set = (&mut host, &mut possible);
            let published = published_over(set, (&read, own, Some(named())), cut, &entries);
            let dropped = published.unwrap().value().ancestry.as_slice().is_empty();
            assert!(
                dropped,
                "{applied:?}: premise: the Publish dropped the suffix"
            );
        }
    }
    let (mut lane, held) = holding(&records, storage, hold);
    let read = lane.read::<ShardRecord>(record()).unwrap();
    let mut lost = LostTries::default();
    let (stepped, due) = suffix_step_under_refused_bounds(
        &mut lane,
        &mut possible,
        (read, own),
        storage,
        bounds,
        &mut lost,
    );
    drop(held.borrow_mut().take());
    let read = stepped.expect("the store commits each write of the step");
    let (committed, behind) = (stored(&read), logged(storage));
    let commits = || records.0.borrow().commit_count(&record());
    let before = commits();
    let mut next = LostTries::default();
    let (stepped, _) = suffix_step_under_refused_bounds(
        &mut lane,
        &mut possible,
        (read, own),
        storage,
        bounds,
        &mut next,
    );
    let read = stepped.expect("the store commits each write of the next step");
    Stepped {
        lost,
        due,
        stored: committed,
        logged: behind,
        next: (next, stored(&read), logged(storage)),
        rewrites: commits() - before,
        pool: storage.capture_lost(),
    }
}

/// The mutex-free run provides the comparison for the same `applied` history.
/// The first run's step counts one lost try for each apply it made and zero for every other kind.
/// After the first step, the store holds the committed ends and the log retains the sampled ends.
/// The next step counts zero lost tries and leaves the log's ends equal to the store's.
/// The first run's step returns the signals that the free history returns, and the pool's count of the owner thread's lost tries stays at 0.
/// The free history counts zero lost tries and lands each end.
fn lost_then_landed(applied: Applied, hold: bool) {
    let stepped = step_behind_a_commit(applied, hold);
    let (tried, sampled, committed, rewrites) = match applied {
        Applied::Certified => {
            let tried = LostTries {
                certification: 1,
                ..LostTries::default()
            };
            (tried, (0, 3), (1, 3), 1)
        }
        Applied::CertifiedAndExtended => {
            let tried = LostTries {
                certification: 1,
                extension: 1,
                ..LostTries::default()
            };
            (tried, (0, 2), (1, 3), 1)
        }
        Applied::Continued => {
            let tried = LostTries {
                continuation: 1,
                ..LostTries::default()
            };
            (tried, (0, 2), (2, 4), 1)
        }
    };
    assert_eq!(
        stepped.lost, tried,
        "{applied:?}: a count of 1 for each kind tried behind the commit"
    );
    assert_eq!(
        (stepped.stored, stepped.logged),
        (committed, sampled),
        "{applied:?}: the store holds the committed ends and the log the ends the sample read"
    );
    assert_eq!(
        (stepped.next, stepped.rewrites),
        ((LostTries::default(), committed, committed), rewrites),
        "{applied:?}: the next step loses no try, raises each stale end by one write and leaves the log's ends at the store's"
    );
    let free = step_behind_a_commit(applied, false);
    assert_eq!(
        (free.lost, free.stored, free.logged),
        (LostTries::default(), committed, committed),
        "{applied:?}: with the mutex free the step counts nothing and lands each end"
    );
    assert!(
        stepped.due.is_some() && stepped.due == free.due,
        "{applied:?}: the signals behind a lost apply, {:?}, are the sampled ones, {:?}",
        stepped.due,
        free.due
    );
    assert_eq!(
        (stepped.pool, free.pool),
        (0, 0),
        "{applied:?}: no try of the lane's reaches the pool's count"
    );
}

/// A step whose applies find the capture mutex held counts one lost try for each apply: the certification alone, the certification and the extension, or the continuation.
/// After that step, the log retains the sampled ends, below the ends the store committed.
/// The next step, with the mutex free, brings the log's ends to the store's.
/// The held step returns the same signals as the mutex-free run, and the pool records zero lost tries for the owner thread.
/// Each history run with the mutex free counts zero lost tries.
#[test]
fn a_step_whose_applies_find_the_capture_mutex_held_counts_each_and_the_next_step_lands_the_ends() {
    lost_then_landed(Applied::Certified, true);
    lost_then_landed(Applied::CertifiedAndExtended, true);
    lost_then_landed(Applied::Continued, true);
}

/// The control: a step whose applies find the mutex free lands them and counts nothing, which the check refuses.
#[test]
#[should_panic(expected = "a count of 1 for each kind tried behind the commit")]
fn negative_control_a_step_whose_applies_land_fails_the_lost_try_check() {
    lost_then_landed(Applied::CertifiedAndExtended, false);
}

/// An open whose placement finds the capture mutex held counts that try and sends no reservation. An open whose
/// placement landed and whose write of the log finds the mutex held, behind the reservation's commit, counts that
/// try, returns the committed read and leaves the log as it was, closed. The repeat, with the mutex free, reuses
/// the reservation with no store write and opens the log at the store's ends, and a further open over the opened
/// log lands its try and opens nothing; neither counts. The four calls share one value that starts from six
/// distinct counts, so each raise adds one to what its member holds and leaves the other members. Each call's
/// decision that the record is spent reads false, and the pool's count of the owner thread's lost tries stays at 0.
#[test]
fn an_open_counts_its_lost_placement_and_its_lost_write_and_its_repeat_opens_the_log() {
    let storage = leaked();
    let (records, mut possible) = named_store();
    let commits = || records.0.borrow().commit_count(&record());
    let before = commits();
    let (mut lane, held) = holding(&records, storage, true);
    let read = lane.read::<ShardRecord>(record()).unwrap();
    let own = Own::of(read.value());
    let bounds = bounds(1);
    let start = LostTries {
        sample: 1,
        continuation: 2,
        certification: 3,
        extension: 4,
        placement: 5,
        open: 6,
    };
    let mut lost = start;

    let busy = storage.pool().capture_lock().unwrap();
    let (opened, spent) = open_suffix_under_refused_bounds(
        &mut lane,
        &mut possible,
        (read, own),
        (storage, &[]),
        bounds,
        &mut lost,
    );
    let (read, opened) = opened.unwrap();
    drop(busy);
    let placement = LostTries {
        placement: 6,
        ..start
    };
    assert_eq!(
        (opened, spent, lost, commits() - before),
        (false, false, placement, 0),
        "a lost placement reserves nothing"
    );

    let (opened, spent) = open_suffix_under_refused_bounds(
        &mut lane,
        &mut possible,
        (read, own),
        (storage, &[]),
        bounds,
        &mut lost,
    );
    let (read, opened) = opened.unwrap();
    drop(held.borrow_mut().take());
    let both = LostTries {
        open: 7,
        ..placement
    };
    assert_eq!(
        (opened, spent, lost, commits() - before),
        (false, false, both, 1),
        "a lost write of the log follows the committed reservation, and its count joins the placement's"
    );
    assert_eq!(
        stored(&read),
        (0, 2),
        "the committed read holds the reservation"
    );
    let tenure = storage.with_suffix(|log| log.tenure()).unwrap();
    assert_eq!(tenure, None, "the log stays closed");

    let (opened, spent) = open_suffix_under_refused_bounds(
        &mut lane,
        &mut possible,
        (read, own),
        (storage, &[]),
        bounds,
        &mut lost,
    );
    let (read, opened) = opened.unwrap();
    assert_eq!(
        (opened, spent, lost, commits() - before),
        (true, false, both, 1),
        "the repeat opens the log over the reservation the store holds and counts nothing"
    );
    assert_eq!(logged(storage), stored(&read));

    let (opened, spent) = open_suffix_under_refused_bounds(
        &mut lane,
        &mut possible,
        (read, own),
        (storage, &[]),
        bounds,
        &mut lost,
    );
    let (_, opened) = opened.unwrap();
    assert_eq!(
        (opened, spent, lost, commits() - before),
        (false, false, both, 1),
        "an open over the opened log lands its try, opens nothing and counts nothing"
    );
    assert_eq!(
        storage.capture_lost(),
        0,
        "no try of the lane's reaches the pool's count"
    );
}

/// A step and an open whose tries find the capture mutex free count nothing, and so do a step and an open over a
/// poisoned mutex, which keep the results a poisoned mutex gives them: no signal and a log left closed. The calls
/// share a value of six distinct counts, which each leaves as it was, and the pool's counts stay at 0.
#[test]
fn a_step_and_an_open_count_nothing_over_a_free_or_a_poisoned_capture_mutex() {
    let poison = |storage: &Storage<TestPlatform>| {
        let unwound = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _guard = storage.pool().capture_lock().unwrap();
            panic!("a panic under the capture mutex");
        }));
        assert!(unwound.is_err());
    };
    let storage = atomic(storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(record()).unwrap();
    let own = Own::of(read.value());
    let bounds = bounds(21);
    let held = LostTries {
        sample: 1,
        continuation: 2,
        certification: 3,
        extension: 4,
        placement: 5,
        open: 6,
    };
    let mut lost = held;
    let (read, opened) = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&storage, &[]),
        bounds,
        &mut lost,
    )
    .0
    .unwrap();
    append(&storage, 1);
    let (stepped, due) = suffix_step_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        &storage,
        bounds,
        &mut lost,
    );
    let read = stepped.unwrap();
    assert!(
        opened && due.is_some(),
        "the open and the step's sample land"
    );
    assert_eq!(
        (stored(&read), logged(&storage)),
        ((1, 3), (1, 3)),
        "the step's certification and its extension land"
    );
    assert_eq!(lost, held, "tries that land leave each count as it was");

    poison(&storage);
    let (stepped, due) = suffix_step_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        &storage,
        bounds,
        &mut lost,
    );
    assert_eq!((stepped.is_ok(), due), (true, None::<SuffixDue>));
    let unplaced = atomic(super::super::sim_tests::storage(1));
    let (records, mut possible) = named_store();
    let mut host = client(&records);
    let read = host.read::<ShardRecord>(record()).unwrap();
    poison(&unplaced);
    let opened = open_suffix_under_refused_bounds(
        &mut host,
        &mut possible,
        (read, own),
        (&unplaced, &[]),
        bounds,
        &mut lost,
    )
    .0;
    assert!(matches!(opened, Ok((_, false))), "{opened:?}");
    assert_eq!(lost, held, "a poisoned mutex leaves each count as it was");
    assert_eq!(
        (storage.capture_lost(), unplaced.capture_lost()),
        (0, 0),
        "no try of the lane's reaches a pool's count"
    );
}
