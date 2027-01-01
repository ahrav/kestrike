//! A page's blocked set enters a tenure's coverage only from the tenure's own acknowledged write, and every
//! acknowledged entry reaches each later tenure that fenced every page.

use std::num::{NonZeroU16, NonZeroU32};

use super::super::super::store::sim::{
    Arm, AsReconciler, Counting, MemLog, Recorder, Request, Requests, Shared,
};
use super::super::super::store::{
    AT_ONCE, Client, ITEM_LIMIT, Key, Outcome, RecordClass, Refusal, Regression, Store, StoreError,
    Tallied, Version, Write,
};
use super::super::super::store_tests::{page, record, seeded, shard};
use super::{
    Answer, Cover, Entry, Fencing, FencingRefusal, Interval, PageReply, PageRequest, Progress,
    Withdraw, decode_entries, page_len, page_of,
};
use crate::failover::records::{CoveragePage, PageFormat, Record, ShardRecord};
use crate::net::ownership::{Shard, ShardGeneration, session_of};
use crate::storage::{CacheVersion, Session, session_at};

fn session_of_shard(shard: Shard) -> Session {
    let store = Shared::new();
    let mut client = process(&store, &MemLog::default());
    let read = client
        .create_shard(ShardRecord { shard, ..record() })
        .unwrap();
    Session::activate(client.bump(&read).unwrap()).unwrap()
}

#[test]
fn fencing_refuses_a_session_of_another_shard_or_generation() {
    let other = Shard::new(shard().get() + 1).unwrap();
    let foreign = session_of_shard(other);
    assert_eq!(
        (foreign.get(), foreign.shard()),
        (earlier().get(), other),
        "two shards' sessions can share their encoding"
    );
    assert_eq!(
        Fencing::new(&record(), &foreign, INTERVALS).err(),
        Some(FencingRefusal::Shard)
    );
    let flipped = ShardRecord {
        generation: ShardGeneration::new(4).unwrap(),
        ..record()
    };
    assert_eq!(
        Fencing::new(&flipped, &earlier(), INTERVALS).err(),
        Some(FencingRefusal::Generation)
    );
    assert!(Fencing::new(&record(), &earlier(), INTERVALS).is_ok());
}

const INTERVALS: usize = 4;

fn earlier() -> Session {
    session_at(3, 0)
}

fn later() -> Session {
    session_at(3, 1)
}

fn next() -> Session {
    session_at(3, 2)
}

fn process(store: &Shared, log: &MemLog) -> Client<Shared, MemLog> {
    Client::open(store.clone(), log.clone()).unwrap()
}

/// A key on page `page` of the fixture's two pages. The cases build further keys of the page from it by flipping
/// the low bit of one or more of its last four bytes, so this is the first of the counted keys of the page whose
/// fifteen such siblings lie on the page too.
fn key_on(page: u16) -> [u8; 32] {
    static KEYS: std::sync::OnceLock<[[u8; 32]; 2]> = std::sync::OnceLock::new();
    let found = |page: u16| {
        let pages = record().pages;
        let with_siblings = |key: &[u8; 32]| {
            (1..16u8).all(|flips| {
                let mut sibling = *key;
                for bit in 0..4 {
                    sibling[28 + bit] ^= (flips >> bit) & 1;
                }
                page_of(&sibling, pages) == page
            })
        };
        super::keys_on(page, pages).find(with_siblings).unwrap()
    };
    KEYS.get_or_init(|| [found(0), found(1)])[usize::from(page)]
}

fn entry(page: u16, low: u64, high: u64) -> Entry {
    (
        key_on(page),
        Interval::new(CacheVersion(low), CacheVersion(high)).unwrap(),
    )
}

fn unfenced(session: &Session) -> Fencing {
    Fencing::new(&record(), session, INTERVALS).unwrap()
}

fn commits(store: &Shared, at: u16) -> usize {
    store.0.borrow().commit_count(&Key::Page(shard(), at))
}

fn fenced(client: &mut Client<Shared, MemLog>, session: &Session) -> Fencing {
    let mut fencing = unfenced(session);
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done));
    }
    fencing
}

fn invalidated(store: &Shared, session: &Session, at: u16) -> Entry {
    let mut client = process(store, &MemLog::default());
    let mut fencing = fenced(&mut client, session);
    let covered = entry(at, 5, 9);
    assert_eq!(
        fencing.cover_page(&mut client, &[covered]),
        Ok(Progress::Done)
    );
    covered
}

fn covers(fencing: &Fencing, (key, interval): Entry) -> bool {
    (interval.low().0..=interval.high().0).all(|v| fencing.partial().covers(&key, CacheVersion(v)))
}

#[test]
fn fence_crash_with_some_pages_fenced_fences_again_under_the_next_session() {
    let store = seeded();
    let acknowledged = invalidated(&store, &earlier(), 0);
    let log = MemLog::default();
    let mut client = process(&store, &log);
    let mut crashed = unfenced(&later());
    assert_eq!(crashed.fence(&mut client, 0), Ok(Progress::Done));
    drop((crashed, client));
    assert_eq!(page(&store, 0).fence, later().get());
    let before = commits(&store, 0);
    let mut client = process(&store, &log);
    let resumed = fenced(&mut client, &next());
    assert_eq!(
        commits(&store, 0),
        before + 1,
        "the restarted tenure writes its own fence over the crashed one"
    );
    assert!(resumed.complete());
    assert!(covers(&resumed, acknowledged));
    for at in 0..2 {
        assert_eq!(page(&store, at).fence, next().get());
    }
}

#[test]
fn fence_timeout_then_refence_or_confirm() {
    for commit in [true, false] {
        let store = seeded();
        let acknowledged = invalidated(&store, &earlier(), 1);
        let mut client = process(&store, &MemLog::default());
        let mut fencing = unfenced(&later());
        store.schedule(Arm::Pass);
        store.schedule(Arm::Timeout { commit });
        assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Unresolved));
        assert!(fencing.known(1).is_none(), "commit {commit}");
        assert!(!covers(&fencing, acknowledged), "commit {commit}");
        assert_eq!(page(&store, 1).fence == later().get(), commit);
        if commit {
            store.schedule(Arm::Pass);
            store.schedule(Arm::Timeout { commit: false });
            assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Unresolved));
            assert!(
                fencing.known(1).is_none(),
                "a read of the own fence adopts nothing before its confirming write"
            );
            assert!(!covers(&fencing, acknowledged));
        }
        let before = commits(&store, 1);
        assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Done));
        assert_eq!(
            commits(&store, 1),
            before + 1,
            "the confirm or the fence is a write"
        );
        assert!(covers(&fencing, acknowledged), "commit {commit}");
        assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Done));
        assert!(fencing.complete());
    }
}

#[test]
fn fence_write_that_returns_unsent_leaves_the_page_unfenced_and_the_next_pass_fences_it() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&later());
    let before = commits(&store, 1);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unsent);
    assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Unresolved));
    assert_eq!(page_tally(&client), (1, 0), "the write took the arm");
    assert!(fencing.known(1).is_none());
    assert_eq!(commits(&store, 1), before, "the page holds no fence write");
    assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Done));
    assert_eq!(commits(&store, 1), before + 1);
    assert_eq!(page(&store, 1).fence, later().get());
}

fn page_tally(client: &Client<Shared, MemLog>) -> (u64, u64) {
    let tally = client.outcomes();
    let count = |outcome| tally.get(RecordClass::Page, outcome);
    (count(Tallied::Refused), count(Tallied::Unknown))
}

#[test]
fn fence_coverage_write_that_returns_unsent_keeps_its_basis_and_its_repeat_commits() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let held = entry(1, 5, 9);
    let basis = fencing.known(1).unwrap().version();
    let before = commits(&store, 1);
    store.schedule(Arm::Unsent);
    let request = fencing.cover_begin(&[held]).unwrap().unwrap();
    let ended = fencing.cover_end(request.run(&mut client));
    assert!(matches!(ended, Ok(Cover::Unresolved)), "{ended:?}");
    assert_eq!(page_tally(&client), (1, 0), "the write took the arm");
    assert_eq!(fencing.known(1).unwrap().version(), basis);
    assert_eq!(commits(&store, 1), before, "the page holds no entry");
    assert!(covers(&fencing, held), "the entry stays in the coverage");
    assert_eq!(fencing.cover_page(&mut client, &[held]), Ok(Progress::Done));
    assert_eq!(commits(&store, 1), before + 1);
    assert_eq!(decode_entries(&page(&store, 1).entries).unwrap(), [held]);
}

/// `Fencing` treats the page's fence as unknown after a throttled fence write, regardless of whether the store
/// committed the write. The next call fences the page with one further write. The client counts the throttled
/// write as unknown.
#[test]
fn fence_write_that_is_throttled_leaves_the_page_unfenced_and_the_next_pass_fences_it() {
    for commit in [false, true] {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = unfenced(&later());
        let before = commits(&store, 1);
        store.schedule(Arm::Pass);
        store.schedule(Arm::Throttled { commit });
        assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Unresolved));
        assert_eq!(page_tally(&client), (0, 1), "commit {commit}");
        assert!(fencing.known(1).is_none(), "commit {commit}");
        assert_eq!(commits(&store, 1), before + usize::from(commit));
        assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Done));
        assert_eq!(commits(&store, 1), before + usize::from(commit) + 1);
        assert_eq!(page(&store, 1).fence, later().get());
    }
}

/// After a throttled coverage write, `Fencing` retains the version as the basis for the retry. When the store left
/// the throttled write uncommitted, the retry commits. When the store committed it, the retry fails its condition,
/// `Fencing` rebases on the version it reads, and the next write commits.
#[test]
fn coverage_write_that_is_throttled_keeps_its_basis_whether_or_not_it_committed() {
    for commit in [false, true] {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = fenced(&mut client, &earlier());
        let held = entry(1, 5, 9);
        let basis = fencing.known(1).unwrap().version();
        let before = commits(&store, 1);
        store.schedule(Arm::Throttled { commit });
        let request = fencing.cover_begin(&[held]).unwrap().unwrap();
        let ended = fencing.cover_end(request.run(&mut client));
        assert!(matches!(ended, Ok(Cover::Throttled)), "{ended:?}");
        assert_eq!(page_tally(&client), (0, 1), "commit {commit}");
        assert_eq!(fencing.known(1).unwrap().version(), basis);
        assert!(covers(&fencing, held), "the entry stays in the coverage");
        let request = fencing.cover_begin(&[held]).unwrap().unwrap();
        let ended = fencing.cover_end(request.run(&mut client));
        if commit {
            let Ok(Cover::Next(reread)) = ended else {
                panic!("the write on the kept basis fails its condition: {ended:?}");
            };
            assert_eq!(commits(&store, 1), before + 1);
            let ended = fencing.cover_end(reread.run(&mut client));
            assert!(matches!(ended, Ok(Cover::Rebased)), "{ended:?}");
            assert_eq!(fencing.cover_page(&mut client, &[held]), Ok(Progress::Done));
        } else {
            assert!(matches!(ended, Ok(Cover::Done)), "{ended:?}");
        }
        assert_eq!(commits(&store, 1), before + 1 + usize::from(commit));
        assert_eq!(decode_entries(&page(&store, 1).entries).unwrap(), [held]);
    }
}

#[test]
fn fence_finding_a_newer_tenure_withdraws() {
    let store = seeded();
    let mut later_client = process(&store, &MemLog::default());
    let holder = fenced(&mut later_client, &later());
    let before = commits(&store, 0);
    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&earlier());
    assert_eq!(
        fencing.fence(&mut client, 0),
        Err(Withdraw::NewerFence {
            page: 0,
            fence: later().get()
        })
    );
    assert_eq!(fencing.partial(), unfenced(&earlier()).partial());
    assert_eq!(commits(&store, 0), before);
    assert_eq!(page(&store, 0).fence, later().get());
    let withdrawn = Err(Withdraw::NewerFence {
        page: 0,
        fence: later().get(),
    });
    let page_one = commits(&store, 1);
    assert_eq!(fencing.fence(&mut client, 1), withdrawn);
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(1, 5, 9)]),
        withdrawn
    );
    assert_eq!(commits(&store, 1), page_one);
    assert!(fencing.coverage().is_none());
    // The later tenure's generation under an odd epoch, which no attempt activates, is a newer fence to that tenure.
    let basis = holder.known(0).unwrap();
    let mut planted = basis.value().clone();
    planted.fence += 1;
    let fence = planted.fence;
    later_client.replace(basis, planted).unwrap();
    let unwritten = Err(Withdraw::NewerFence { page: 0, fence });
    assert_eq!(unfenced(&later()).fence(&mut client, 0), unwritten);
}

#[test]
fn fence_of_a_page_the_store_lacks_withdraws_and_latches() {
    let store = seeded();
    let three = ShardRecord {
        pages: NonZeroU16::new(3).unwrap(),
        ..record()
    };
    let mut client = process(&store, &MemLog::default());
    let mut fencing = Fencing::new(&three, &earlier(), INTERVALS).unwrap();
    let absent = Err(Withdraw::Store(StoreError::Absent));
    assert_eq!(fencing.fence(&mut client, 2), absent);
    assert!(fencing.known(2).is_none());
    let before = commits(&store, 0);
    assert_eq!(fencing.fence(&mut client, 0), absent);
    assert_eq!(commits(&store, 0), before);
}

#[test]
fn fence_rejected_saturated_write_withdraws() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    store.0.borrow_mut().limit = page_len(0) - 1;
    let before = commits(&store, 1);
    let rejected = Err(Withdraw::Store(StoreError::Refused(Refusal::Rejected)));
    assert_eq!(fencing.cover_page(&mut client, &[entry(1, 5, 9)]), rejected);
    assert_eq!(commits(&store, 1), before);
    assert!(!page(&store, 1).saturated);
    assert!(fencing.coverage().is_none());
    assert_eq!(fencing.cover_page(&mut client, &[entry(1, 5, 9)]), rejected);
    assert_eq!(commits(&store, 1), before);
}

#[test]
fn fence_pending_covers_keep_memory_within_the_page_bounds() {
    let store = seeded();
    let capped = ShardRecord {
        page_cap: NonZeroU32::new(page_len(3) as u32).unwrap(),
        ..record()
    };
    let mut client = process(&store, &MemLog::default());
    let mut fencing = Fencing::new(&capped, &earlier(), 2).unwrap();
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Done));
    let before = commits(&store, 1);
    let hulled = key_on(1);
    for low in [1, 10, 20] {
        assert_eq!(
            fencing.cover_page(&mut client, &[entry(1, low, low)]),
            Ok(Progress::Unresolved)
        );
    }
    assert!(
        fencing.partial().covers(&hulled, CacheVersion(15)),
        "the hull"
    );
    let mut sibling = hulled;
    for (at, low) in [(31, 1), (30, 5), (29, 9)] {
        sibling[at] ^= 1;
        let pending = (
            sibling,
            Interval::new(CacheVersion(low), CacheVersion(low)).unwrap(),
        );
        assert_eq!(
            fencing.cover_page(&mut client, &[pending]),
            Ok(Progress::Unresolved)
        );
    }
    let mut unseen = hulled;
    unseen[28] ^= 1;
    assert!(
        fencing.partial().covers(&unseen, CacheVersion(u64::MAX)),
        "the page saturates in memory"
    );
    assert_eq!(commits(&store, 1), before);
}

#[test]
fn fence_successor_crashing_mid_fence_keeps_every_acknowledged_entry() {
    let store = seeded();
    let mut first_client = process(&store, &MemLog::default());
    let mut first_tenure = fenced(&mut first_client, &earlier());
    let first = entry(0, 5, 9);
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[first]),
        Ok(Progress::Done)
    );
    let successor_log = MemLog::default();
    let mut client = process(&store, &successor_log);
    let mut crashed = unfenced(&later());
    assert_eq!(crashed.fence(&mut client, 1), Ok(Progress::Done));
    drop((crashed, client));
    let late = entry(0, 20, 21);
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[late]),
        Ok(Progress::Done),
        "page 0 is still the earlier tenure's while the successor is down"
    );
    let mut client = process(&store, &successor_log);
    let resumed = fenced(&mut client, &next());
    for (acknowledged, at) in [
        (first, "ahead of the crash"),
        (late, "on the page the crashed successor had not fenced"),
    ] {
        assert!(
            covers(&resumed, acknowledged),
            "the next tenure lost an entry acknowledged {at}"
        );
    }
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[entry(0, 30, 30)]),
        Err(Withdraw::NewerFence {
            page: 0,
            fence: next().get()
        })
    );
}

#[test]
fn fence_control_marking_a_page_fenced_on_a_read_loses_an_acknowledgment() {
    let store = seeded();
    let mut first_client = process(&store, &MemLog::default());
    let mut first_tenure = fenced(&mut first_client, &earlier());
    let acknowledged = entry(0, 1, 2);

    let mut control_client = process(&store, &MemLog::default());
    let mut control = unfenced(&later());
    for at in 0..2 {
        assert_eq!(
            control.read_as_fenced(&mut control_client, at),
            Progress::Done
        );
    }
    assert!(control.complete());
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[acknowledged]),
        Ok(Progress::Done)
    );
    assert!(
        !covers(&control, acknowledged),
        "the control lost an acknowledged invalidation"
    );

    let mut successor_client = process(&store, &MemLog::default());
    let successor = fenced(&mut successor_client, &later());
    assert!(covers(&successor, acknowledged));
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[entry(0, 3, 4)]),
        Err(Withdraw::NewerFence {
            page: 0,
            fence: later().get()
        })
    );
}

#[test]
fn fence_failing_its_condition_adopts_nothing_until_a_fresh_fence() {
    let store = seeded();
    let mut first_client = process(&store, &MemLog::default());
    let mut first_tenure = fenced(&mut first_client, &earlier());
    let delayed = entry(0, 5, 9);
    store.schedule(Arm::Delay);
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[delayed]),
        Ok(Progress::Unresolved)
    );
    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&later());
    store.schedule(Arm::StaleRead);
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Unresolved));
    let current = stored_version(&store);
    assert_eq!(
        store.0.borrow().drained,
        [Outcome::Committed(current)],
        "the read overlapped the delayed write's commit"
    );
    assert!(fencing.known(0).is_none());
    assert!(!covers(&fencing, delayed));
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Done));
    assert!(covers(&fencing, delayed));
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[delayed]),
        Err(Withdraw::NewerFence {
            page: 0,
            fence: later().get()
        })
    );
    assert_eq!(
        fencing.fence(&mut client, 2),
        Err(Withdraw::NoPage { page: 2 })
    );
}

#[test]
fn fence_retried_coverage_after_a_committed_timeout_writes_one_entry() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let retried = entry(1, 5, 9);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Unresolved)
    );
    let before = commits(&store, 1);
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Unresolved),
        "the stale basis fails its condition and the re-read becomes the basis"
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Done),
        "the acknowledgment rests on a write of the retry's own"
    );
    assert_eq!(commits(&store, 1), before + 1);
    assert_eq!(decode_entries(&page(&store, 1).entries).unwrap(), [retried]);
    let held = fencing.partial().clone();
    let inside = (
        retried.0,
        Interval::new(CacheVersion(6), CacheVersion(7)).unwrap(),
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[inside]),
        Ok(Progress::Done)
    );
    assert_eq!(
        commits(&store, 1),
        before + 2,
        "a contained interval's acknowledgment still rests on its own write"
    );
    assert_eq!(decode_entries(&page(&store, 1).entries).unwrap(), [retried]);
    assert_eq!(fencing.partial(), &held);
}

/// A write that follows a re-read merges into the keys the re-read brought: another writer of the tenure's fence
/// adds an interval of a second key to the page, the tenure's write fails its condition and adopts the re-read
/// page, and the next write, which carries an interval of the second key inside the stored one, leaves that key's
/// stored interval alone and adds the first key's.
#[test]
fn a_write_after_a_reread_merges_into_the_keys_the_reread_brought() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let first = entry(1, 5, 6);
    let mut second = entry(1, 1, 9);
    second.0[31] ^= 1;
    let mut other = process(&store, &MemLog::default());
    let read = other.read::<CoveragePage>(Key::Page(shard(), 1)).unwrap();
    let grown = CoveragePage {
        entries: super::encode_entries(&[second]),
        ..read.value().clone()
    };
    other.replace(&read, grown).unwrap();
    assert_eq!(
        fencing.cover_page(&mut client, &[first]),
        Ok(Progress::Unresolved),
        "the failed condition re-read the page"
    );
    let inside = (second.0, entry(1, 3, 4).1);
    assert_eq!(
        fencing.cover_page(&mut client, &[first, inside]),
        Ok(Progress::Done)
    );
    assert_eq!(
        decode_entries(&page(&store, 1).entries).unwrap(),
        [second, first]
    );
}

#[test]
fn fence_size_rejection_on_a_stale_basis_saturates_the_current_page() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let first = entry(1, 5, 9);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[first]),
        Ok(Progress::Unresolved)
    );
    let stale = fencing.known(1).unwrap().version();
    store.0.borrow_mut().limit = page_len(0);
    let mut second = first;
    second.0[31] ^= 1;
    assert_eq!(
        fencing.cover_page(&mut client, &[second]),
        Ok(Progress::Done)
    );
    assert!(fencing.known(1).unwrap().version() > stale);
    assert!(page(&store, 1).saturated);
    assert_eq!(
        commits(&store, 1),
        4,
        "create, fence, the timed-out write, saturation"
    );
}

#[test]
fn fence_saturated_write_failing_its_condition_rereads() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let first = entry(1, 5, 9);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[first]),
        Ok(Progress::Unresolved)
    );
    let stale = fencing.known(1).unwrap().version();
    store.0.borrow_mut().limit = page_len(0);
    let mut second = first;
    second.0[31] ^= 1;
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        fencing.cover_page(&mut client, &[second]),
        Ok(Progress::Unresolved),
        "the saturated write on the kept stale basis fails its condition"
    );
    assert!(
        fencing.known(1).unwrap().version() > stale,
        "the failed condition re-read the page"
    );
    assert!(!page(&store, 1).saturated);
    assert_eq!(
        fencing.cover_page(&mut client, &[second]),
        Ok(Progress::Done)
    );
    assert!(page(&store, 1).saturated);
}

#[test]
fn fence_saturated_write_failing_its_condition_with_an_unavailable_reread_keeps_the_basis() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let first = entry(1, 5, 9);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[first]),
        Ok(Progress::Unresolved)
    );
    let stale = fencing.known(1).unwrap().version();
    store.0.borrow_mut().limit = page_len(0);
    let mut second = first;
    second.0[31] ^= 1;
    for arm in [Arm::Pass, Arm::Unavailable, Arm::Pass, Arm::Unavailable] {
        store.schedule(arm);
    }
    assert_eq!(
        fencing.cover_page(&mut client, &[second]),
        Ok(Progress::Unresolved)
    );
    assert_eq!(fencing.known(1).unwrap().version(), stale);
    assert!(!page(&store, 1).saturated);
    assert_eq!(
        fencing.cover_page(&mut client, &[second]),
        Ok(Progress::Done)
    );
    assert!(page(&store, 1).saturated);
}

#[test]
fn fence_terminal_store_error_latches_the_withdrawal() {
    let store = seeded();
    let mut denied = Client::open(AsReconciler(store.clone()), MemLog::default()).unwrap();
    let mut fencing = unfenced(&earlier());
    let refused = Err(Withdraw::Store(StoreError::Refused(Refusal::Denied)));
    assert_eq!(fencing.fence(&mut denied, 0), refused);
    assert!(fencing.known(0).is_none());
    assert_eq!(commits(&store, 0), 1);
    let mut client = process(&store, &MemLog::default());
    assert_eq!(
        fencing.fence(&mut client, 0),
        refused,
        "the withdrawal is latched"
    );
    assert_eq!(commits(&store, 0), 1);

    let mut covering = fenced(&mut client, &earlier());
    let before = commits(&store, 1);
    assert_eq!(covering.cover_page(&mut denied, &[entry(1, 5, 9)]), refused);
    assert_eq!(commits(&store, 1), before);
    assert!(covering.coverage().is_none());
    assert_eq!(covering.cover_page(&mut client, &[entry(1, 5, 9)]), refused);
    assert_eq!(commits(&store, 1), before);
}

#[test]
fn fence_cover_waits_for_every_page() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&earlier());
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Done));
    let waiting = entry(0, 5, 9);
    let before = commits(&store, 0);
    assert_eq!(
        fencing.cover_page(&mut client, &[waiting]),
        Ok(Progress::Unresolved)
    );
    assert_eq!(commits(&store, 0), before);
    assert!(fencing.coverage().is_none());
    assert!(covers(&fencing, waiting));
    assert_eq!(fencing.fence(&mut client, 1), Ok(Progress::Done));
    assert_eq!(
        fencing.cover_page(&mut client, &[waiting]),
        Ok(Progress::Done)
    );
    assert_eq!(decode_entries(&page(&store, 0).entries).unwrap(), [waiting]);
}

/// A page that the fence step refuses as malformed is neither written nor adopted. The earlier tenure fences page 0,
/// an exact-version write on the store double plants the row's page over that value, and the later tenure fences
/// page 0 under a page bound of one entry. Three rows plant, under the earlier tenure's fence, entry bytes that do not
/// decode, an entry of a key of page 1 and two entries. Three rows plant one entry of page 0 under a fence below the
/// later tenure's session that is no activated session: fence 1 and fence 2, whose generation is zero under an odd
/// and under an even epoch, and the tenure's generation with epoch 1, which is odd. Every row holds the malformed
/// refusal of page 0, no known value of the page, the coverage of a fresh fencing, the stored page at its planted
/// value and version with no further commit, and the same refusal for page 1, latched. Behind each row a fresh
/// fencing of the later tenure fences every page in one call over a store that counts its requests, under a record
/// of one page more than the `AT_ONCE` reads of one group: it answers the same refusal, and the store serves the
/// reads of the one group that held page 0 and no write, so a fence step that reads on behind that group fails.
///
/// A last row is the control of the three under a fence that is no activated session. It plants the same entry
/// under the later tenure's generation at epoch zero, a seal, which is no activated session either. The step
/// fences it as it fences an empty page: the fence of page 0 is done, the stored page holds the tenure's session
/// over the planted entry, and the entry is in the tenure's coverage.
#[test]
fn fence_refusing_an_undecodable_misplaced_or_oversized_page_writes_nothing() {
    let misplaced = entry(1, 1, 1);
    let mut sibling = entry(0, 1, 1);
    sibling.0[31] ^= 1;
    let oversized = super::encode_entries(&[entry(0, 1, 1), sibling]);
    // The one entry of the rows that the fence alone refuses lies on page 0 of two pages and of `AT_ONCE + 1`,
    // since it lies on page 0 of their product: under the wide record below those pages are well formed as well,
    // and their fence is what refuses them.
    let both = NonZeroU16::new(2 * (AT_ONCE as u16 + 1)).unwrap();
    let planted_entry = (super::key_on(0, both, 0), entry(0, 1, 1).1);
    let held = super::encode_entries(&[planted_entry]);
    let lower = earlier().get();
    let odd = session_of(record().generation.get() as u32, 1);
    let seal = session_of(record().generation.get() as u32, 0);
    for (fence, entries, cap) in [
        (lower, vec![0; 47], page_len(1)),
        (lower, super::encode_entries(&[misplaced]), page_len(1)),
        (lower, oversized, page_len(1)),
        (1, held.clone(), page_len(1)),
        (2, held.clone(), page_len(1)),
        (odd, held.clone(), page_len(1)),
        (seal, held, page_len(1)),
    ] {
        let capped = ShardRecord {
            page_cap: NonZeroU32::new(cap as u32).unwrap(),
            ..record()
        };
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut writer = unfenced(&earlier());
        assert_eq!(writer.fence(&mut client, 0), Ok(Progress::Done));
        let basis = writer.known(0).unwrap();
        let planted = CoveragePage {
            fence,
            entries,
            ..basis.value().clone()
        };
        // A client's write refuses a fence below its basis's, so the plant is the store double's own write.
        let key = Key::Page(shard(), 0);
        let write = Write::Exact {
            expect: basis.version(),
            value: planted.encode(),
        };
        let Outcome::Committed(version) = store.clone().write(&key, &write) else {
            panic!("the plant under fence {fence:#x} commits");
        };
        let before = commits(&store, 0);
        let mut fencing = Fencing::new(&capped, &later(), INTERVALS).unwrap();
        let mut successor = process(&store, &MemLog::default());
        if fence == seal {
            let fenced = fencing.fence(&mut successor, 0);
            assert_eq!(fenced, Ok(Progress::Done), "the fence of the sealed page");
            let stored = page(&store, 0);
            assert_eq!(
                (stored.fence, stored.entries),
                (later().get(), planted.entries)
            );
            assert!(covers(&fencing, planted_entry), "the sealed page's entry");
            continue;
        }
        let malformed = Err(Withdraw::Malformed { page: 0 });
        assert_eq!(
            fencing.fence(&mut successor, 0),
            malformed,
            "the fence of the page planted under fence {fence:#x}"
        );
        assert!(fencing.known(0).is_none());
        let fresh = Fencing::new(&capped, &later(), INTERVALS).unwrap();
        assert_eq!(fencing.partial(), fresh.partial());
        assert_eq!(page(&store, 0), planted);
        let stored = store.0.borrow().current(&key).map(|item| item.version);
        assert_eq!(stored, Some(version));
        assert_eq!(commits(&store, 0), before);
        assert_eq!(fencing.fence(&mut successor, 1), malformed, "latched");
        // The reads of a fence of every page go out a group of `AT_ONCE` pages at a time. The record below holds one
        // page more than a group, so page 0 stands in the first group and the last page in a group behind it.
        let wide = ShardRecord {
            pages: NonZeroU16::new(AT_ONCE as u16 + 1).unwrap(),
            ..capped
        };
        for at in capped.pages.get()..wide.pages.get() {
            let empty = Write::Create(CoveragePage::default().encode());
            let created = store.clone().write(&Key::Page(shard(), at), &empty);
            assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
        }
        let requests = Requests::default();
        let counting = Counting {
            store: store.clone(),
            requests: requests.clone(),
        };
        let mut batch = Client::open(counting, MemLog::default()).unwrap();
        let opened = requests.seen();
        let mut every = Fencing::new(&wide, &later(), INTERVALS).unwrap();
        assert_eq!(
            every.fence_all(&mut batch),
            malformed,
            "the fence of every page over the page planted under fence {fence:#x}"
        );
        let seen = requests.seen();
        assert_eq!(
            (seen.0 - opened.0, seen.1 - opened.1),
            (AT_ONCE, 0),
            "the page reads and writes the store served for the fence of every page: the reads of the one group \
             that held page 0, and no write"
        );
    }
}

/// A stored page that reads saturated and holds entries refuses as malformed at a successor's fence: nothing of it
/// is adopted and nothing is written (row one). The same flag with no entry fences as a saturated page (row two),
/// and the same interval with the flag clear fences as an interval (row three). Under the fence of a tenure later
/// than the successor, the refused page answers as a newer fence, ahead of the form check (row four), and under the
/// successor's own fence it refuses as row one does (row five), as the flag beside two intervals does (row six).
/// The three rows that refuse as malformed run last, row one first. Behind each refused row a fresh fencing of the
/// successor fences every page in one call, which returns the row's refusal and writes no page.
#[test]
fn fence_refusing_a_saturated_page_that_holds_entries_writes_nothing() {
    let held = entry(0, 5, 9);
    let two = [held, entry(0, 11, 12)];
    let (lower, own, above) = (earlier().get(), later().get(), next().get());
    let malformed = Err(Withdraw::Malformed { page: 0 });
    let newer = Err(Withdraw::NewerFence {
        page: 0,
        fence: above,
    });
    let done = Ok(Progress::Done);
    let every: &[u64] = &[0, 4, 5, 9, 10, u64::MAX];
    let none: &[Entry] = &[];
    for (row, fence, saturated, entries, answer, covered) in [
        ("row two", lower, true, none, done, every),
        ("row three", lower, false, &[held][..], done, &[5, 9][..]),
        ("row four", above, true, &[held][..], newer, &[][..]),
        ("row one", lower, true, &[held][..], malformed, &[][..]),
        ("row five", own, true, &[held][..], malformed, &[][..]),
        ("row six", lower, true, &two[..], malformed, &[][..]),
    ] {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut writer = unfenced(&earlier());
        assert_eq!(writer.fence(&mut client, 0), Ok(Progress::Done));
        let planted = CoveragePage {
            fence,
            saturated,
            entries: super::encode_entries(entries),
            ..CoveragePage::default()
        };
        let basis = writer.known(0).unwrap();
        client.replace(basis, planted.clone()).unwrap();
        let before = commits(&store, 0);
        let mut fencing = unfenced(&later());
        let mut successor = process(&store, &MemLog::default());
        assert_eq!(
            fencing.fence(&mut successor, 0),
            answer,
            "{row}: the fence of the planted page"
        );
        assert_eq!(fencing.known(0).is_some(), answer.is_ok(), "{row}");
        for &version in every {
            assert_eq!(
                fencing.partial().covers(&held.0, CacheVersion(version)),
                covered.contains(&version),
                "{row}: version {version}"
            );
        }
        let stored = match answer {
            Ok(_) => CoveragePage {
                fence: own,
                ..planted
            },
            Err(_) => {
                assert_eq!(fencing.partial(), unfenced(&later()).partial(), "{row}");
                planted
            }
        };
        assert_eq!(page(&store, 0), stored, "{row}");
        assert_eq!(
            commits(&store, 0),
            before + usize::from(answer.is_ok()),
            "{row}"
        );
        assert_eq!(
            fencing.fence(&mut successor, 1),
            answer,
            "{row}: the next page"
        );
        if answer.is_err() {
            let unwritten = [commits(&store, 0), commits(&store, 1)];
            let mut batch = process(&store, &MemLog::default());
            assert_eq!(
                unfenced(&later()).fence_all(&mut batch),
                answer,
                "{row}: the fence of every page"
            );
            assert_eq!(
                [commits(&store, 0), commits(&store, 1)],
                unwritten,
                "{row}: the fence of every page writes none"
            );
        }
    }
}

#[test]
fn fence_earlier_write_held_across_the_successor_fence_is_refused() {
    let store = seeded();
    let mut first_client = process(&store, &MemLog::default());
    let mut first_tenure = fenced(&mut first_client, &earlier());
    let acknowledged = entry(0, 1, 2);
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[acknowledged]),
        Ok(Progress::Done)
    );
    let held = entry(0, 5, 9);
    store.schedule(Arm::Hold);
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[held]),
        Ok(Progress::Unresolved)
    );
    let mut client = process(&store, &MemLog::default());
    let mut successor = fenced(&mut client, &later());
    let own = entry(0, 20, 20);
    assert_eq!(
        successor.cover_page(&mut client, &[own]),
        Ok(Progress::Done)
    );
    let stored = page(&store, 0);
    assert_eq!(store.release(), [Outcome::NotCommitted(Refusal::Condition)]);
    assert_eq!(page(&store, 0), stored);
    assert_eq!(
        decode_entries(&stored.entries).unwrap(),
        [acknowledged, own]
    );
    assert_eq!(
        first_tenure.cover_page(&mut first_client, &[held]),
        Err(Withdraw::NewerFence {
            page: 0,
            fence: later().get()
        })
    );
    assert!(covers(&successor, acknowledged) && covers(&successor, own));
    assert!(!covers(&successor, held));
}

#[test]
fn fence_cover_on_a_saturated_page_writes_and_carries_the_saturation() {
    let store = seeded();
    let one_entry = ShardRecord {
        page_cap: NonZeroU32::new(page_len(1) as u32).unwrap(),
        ..record()
    };
    let mut client = process(&store, &MemLog::default());
    let mut fencing = Fencing::new(&one_entry, &earlier(), INTERVALS).unwrap();
    for at in 0..2 {
        assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done));
    }
    let first = entry(0, 5, 9);
    let mut second = first;
    second.0[31] ^= 1;
    for covered in [first, second] {
        assert_eq!(
            fencing.cover_page(&mut client, &[covered]),
            Ok(Progress::Done)
        );
    }
    assert!(page(&store, 0).saturated);
    let before = commits(&store, 0);
    let mut third = first;
    third.0[30] ^= 1;
    assert_eq!(
        fencing.cover_page(&mut client, &[third]),
        Ok(Progress::Done)
    );
    assert_eq!(commits(&store, 0), before + 1);
    assert!(page(&store, 0).saturated && page(&store, 0).entries.is_empty());
    assert_eq!(
        fencing.growth(),
        super::Growth {
            saturated_pages: 1,
            largest_page_bytes: page_len(0),
            pairs: 0,
            held_saturated_pages: 0,
        }
    );
    let mut successor_client = process(&store, &MemLog::default());
    let successor = fenced(&mut successor_client, &later());
    let coverage = successor.coverage().unwrap();
    for key in [first.0, second.0, third.0] {
        for version in [0, 7, u64::MAX] {
            assert!(coverage.covers(&key, CacheVersion(version)));
        }
    }
}

#[test]
fn fence_unavailable_reads_adopt_nothing() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&earlier());
    let before = commits(&store, 0);
    store.schedule(Arm::Unavailable);
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Unresolved));
    assert!(fencing.known(0).is_none());
    assert_eq!(commits(&store, 0), before);
    for at in 0..2 {
        assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done));
    }

    let retried = entry(0, 5, 9);
    store.schedule(Arm::Timeout { commit: true });
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Unresolved)
    );
    let basis = fencing.known(0).unwrap().clone();
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Unresolved)
    );
    assert_eq!(fencing.known(0), Some(&basis));
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Unresolved)
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[retried]),
        Ok(Progress::Done)
    );

    store.0.borrow_mut().limit = page(&store, 1).encode().len();
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(1, 2, 2)]),
        Ok(Progress::Done)
    );
    assert!(page(&store, 1).saturated);
}

#[test]
fn fencing_refuses_a_page_cap_below_the_empty_page() {
    let empty = CoveragePage::default().encode().len();
    for (cap, admitted) in [(empty - 1, false), (empty, true)] {
        let capped = ShardRecord {
            page_cap: NonZeroU32::new(cap as u32).unwrap(),
            ..record()
        };
        assert_eq!(
            Fencing::new(&capped, &earlier(), INTERVALS).err(),
            (!admitted).then_some(FencingRefusal::PageCap)
        );
    }
}

/// `fence_all` reads every unfenced page before it writes any: a newer fence on the last page withdraws the tenure
/// with no page written, and over pages that hold no newer fence one call fences every page with one write each.
#[test]
fn fence_all_reads_every_page_before_writing_any() {
    let store = seeded();
    let mut later_client = process(&store, &MemLog::default());
    let last = record().pages.get() - 1;
    assert_eq!(
        unfenced(&later()).fence(&mut later_client, last),
        Ok(Progress::Done)
    );
    let before: Vec<usize> = (0..=last).map(|at| commits(&store, at)).collect();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&earlier());
    assert_eq!(
        fencing.fence_all(&mut client),
        Err(Withdraw::NewerFence {
            page: last,
            fence: later().get()
        })
    );
    let after: Vec<usize> = (0..=last).map(|at| commits(&store, at)).collect();
    assert_eq!(after, before, "no page is written");
    assert!(fencing.coverage().is_none());

    let mut client = process(&store, &MemLog::default());
    let mut fencing = unfenced(&next());
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Done));
    for at in 0..=last {
        assert_eq!(commits(&store, at), before[usize::from(at)] + 1);
        assert_eq!(page(&store, at).fence, next().get());
    }
    assert!(fencing.coverage().is_some());
}

/// `fence_all` makes the fence of every page durable in the watermark with two log writes, one after the reads and
/// one after the writes, and a call over fully fenced pages writes nothing.
#[test]
fn fence_all_settles_its_reads_and_its_writes_with_one_log_write_each() {
    use super::super::super::store_tests::Counted;

    let store = seeded();
    let log = Counted::default();
    let mut client = Client::open(store.clone(), log.clone()).unwrap();
    let opened = log.writes.get();
    let mut fencing = unfenced(&later());
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Done));
    assert_eq!(log.writes.get(), opened + 2);
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Done));
    assert_eq!(log.writes.get(), opened + 2);
}

/// The later tenure fences page 1, so the earlier tenure's `fence_all` reads both pages and latches the newer
/// fence. The client stays admitted: its next read of the shard record succeeds and is the one request the store
/// then counts. Two more `fence_all` calls return the identical withdrawal, and the store's read and write counts
/// stay as they were before them.
#[test]
fn fence_all_on_a_latched_withdrawal_returns_it_with_no_read_or_write_sent() {
    let store = seeded();
    assert_eq!(record().pages.get(), 2);
    let mut successor = process(&store, &MemLog::default());
    assert_eq!(
        unfenced(&later()).fence(&mut successor, 1),
        Ok(Progress::Done)
    );

    let requests = Requests::default();
    let counting = Counting {
        store: store.clone(),
        requests: requests.clone(),
    };
    let mut client = Client::open(counting, MemLog::default()).unwrap();
    let mut fencing = unfenced(&earlier());
    let opened = requests.seen();
    let withdrawal = Withdraw::NewerFence {
        page: 1,
        fence: later().get(),
    };
    assert_eq!(fencing.fence_all(&mut client), Err(withdrawal));
    assert_eq!(
        requests.seen(),
        (opened.0 + 2, opened.1),
        "the latching call read both pages and wrote none"
    );

    assert!(client.read::<ShardRecord>(Key::Shard(shard())).is_ok());
    let latched = requests.seen();
    assert_eq!(latched, (opened.0 + 3, opened.1));

    for call in 0..2 {
        assert_eq!(fencing.fence_all(&mut client), Err(withdrawal), "{call}");
        assert_eq!(
            requests.seen(),
            latched,
            "call {call}: a latched withdrawal returns before requests begin"
        );
    }
    assert!(fencing.coverage().is_none());
}

/// `fence_all` holds each page to the tenure's page bound as the client shows its read. Two stored pages hold two
/// entries each, written through the client under the shard's larger bound, and the store admits each as one item.
/// A successor whose page bound is the stored pages' length fences both, with one read and one write of each (the
/// control at the bound, first). A successor whose bound is one entry short withdraws as malformed for page 0: the
/// store serves the two page reads of the one store call and no write, and both stored pages stand as written (the
/// row above the bound, second).
///
/// Two more rows hold what the fence does around that refusal. With page 0 under the fence of a tenure later than
/// the successor and the bound at the pages' length, the newer fence answers for page 0 and no page is written
/// (the third row). With the bound one entry short and the successor's log failing, the log's error answers for
/// page 0, whose mark the read raised, ahead of the page's own refusal (the fourth row).
///
/// Two rows hold the order of those answers. With page 0 above the bound and under the later tenure's fence, the
/// newer fence answers, ahead of the length compare (the fifth row). With the bound at the pages' length, page 1
/// under the later tenure's fence, its mark held from the successor's earlier read and the log failing, the log's
/// error answers for page 0, whose read passed its check and raised its mark, ahead of page 1's newer fence: the
/// log's error is read from every page's result, where a fence that read it from the refused page alone would
/// answer the newer fence (the sixth row).
///
/// With the bound at the pages' length and the successor's log failing, no check ends the reads: both pages are
/// read, the log's error answers for page 0, whose mark the read raised, and no page is written, where a fence that
/// read the log's error only behind a refusal would answer that the pages stay unresolved (the seventh row).
#[test]
fn fence_all_holds_each_page_to_the_page_bound_as_its_read_returns() {
    let stored = page_len(2);
    let (short, lower, above) = (page_len(1), earlier().get(), next().get());
    let done = Ok(Progress::Done);
    let malformed = Err(Withdraw::Malformed { page: 0 });
    let newer = Err(Withdraw::NewerFence {
        page: 0,
        fence: above,
    });
    let unlogged = Err(Withdraw::Store(StoreError::Log));
    for (row, cap, fences, held, fails, answer, served) in [
        (
            "at the bound",
            stored,
            [lower; 2],
            false,
            false,
            done,
            (2, 2),
        ),
        (
            "above the bound",
            short,
            [lower; 2],
            false,
            false,
            malformed,
            (2, 0),
        ),
        (
            "a newer fence at the bound",
            stored,
            [above, lower],
            false,
            false,
            newer,
            (2, 0),
        ),
        (
            "above the bound, the log fails",
            short,
            [lower; 2],
            false,
            true,
            unlogged,
            (2, 0),
        ),
        (
            "a newer fence above the bound",
            short,
            [above, lower],
            false,
            false,
            newer,
            (2, 0),
        ),
        (
            "a newer fence behind a mark the log fails to record",
            stored,
            [lower, above],
            true,
            true,
            unlogged,
            (2, 0),
        ),
        (
            "at the bound, the log fails",
            stored,
            [lower; 2],
            false,
            true,
            unlogged,
            (2, 0),
        ),
    ] {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let writer = fenced(&mut client, &earlier());
        let planted = [(0, fences[0]), (1, fences[1])].map(|(at, fence)| {
            let mut sibling = entry(at, 1, 1);
            sibling.0[31] ^= 1;
            let planted = CoveragePage {
                fence,
                saturated: false,
                entries: super::encode_entries(&[entry(at, 1, 1), sibling]),
                ..CoveragePage::default()
            };
            client
                .replace(writer.known(at).unwrap(), planted.clone())
                .unwrap();
            assert_eq!(planted.encoded_len(), stored, "{row}: page {at}");
            planted
        });
        let capped = ShardRecord {
            page_cap: NonZeroU32::new(cap as u32).unwrap(),
            ..record()
        };
        let requests = Requests::default();
        let counting = Counting {
            store: store.clone(),
            requests: requests.clone(),
        };
        let log = MemLog::default();
        let mut successor = Client::open(counting, log.clone()).unwrap();
        if held {
            successor
                .read::<CoveragePage>(Key::Page(shard(), 1))
                .unwrap();
        }
        log.fail.set(fails);
        let opened = requests.seen();
        let mut fencing = Fencing::new(&capped, &later(), INTERVALS).unwrap();
        assert_eq!(
            fencing.fence_all(&mut successor),
            answer,
            "{row}: the fence of every page"
        );
        let seen = requests.seen();
        let (reads, writes) = (seen.0 - opened.0, seen.1 - opened.1);
        assert_eq!(
            (reads, writes),
            served,
            "{row}: the store served {reads} page reads and {writes} page writes"
        );
        for (at, planted) in (0..).zip(planted) {
            assert_eq!(
                fencing.known(at).is_some(),
                answer.is_ok(),
                "{row}: page {at}"
            );
            let stored = match answer {
                Ok(_) => CoveragePage {
                    fence: later().get(),
                    ..planted
                },
                Err(_) => planted,
            };
            assert_eq!(page(&store, at), stored, "{row}: the stored page {at}");
        }
    }
}

/// `fence_all` ends its reads at a page whose check withdraws and at no other result. A page read that returns no
/// value withdraws nothing: the fence reads the page behind it and fences that page, the store having served two
/// page reads and one page write, and the next call reads and fences the one page left (the first part). A page the
/// store lacks, the second of three, withdraws with the store's error for that page: the store serves the three
/// page reads of the one store call and no write, so it writes nothing of the page ahead of the missing one, whose
/// read passed its check, and nothing of the page behind it; both stand as they were created (the second part).
///
/// The reads of a fence go to the store sixteen a call, and a refused page ends them at its own call. Of seventeen
/// pages, a store that lacks page 0 serves the sixteen page reads of the first call and none of page 16; one that
/// lacks page 16 serves all seventeen; neither serves a write (the third part). A fence that reads every page ahead
/// of its checks serves seventeen in both, and one that reads a page a call serves one in the first.
#[test]
fn fence_all_reads_on_behind_a_read_that_returns_no_value_and_ends_at_a_store_error() {
    let counted = |store: &Shared| {
        let requests = Requests::default();
        let counting = Counting {
            store: store.clone(),
            requests: requests.clone(),
        };
        (Client::open(counting, MemLog::default()).unwrap(), requests)
    };
    let empty = CoveragePage::default();

    let store = seeded();
    let (mut client, requests) = counted(&store);
    let mut fencing = unfenced(&later());
    let opened = requests.seen();
    store.schedule(Arm::Unavailable);
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Unresolved));
    assert_eq!(
        requests.seen(),
        (opened.0 + 2, opened.1 + 1),
        "behind page 0's read, which returned no value, the fence read page 1 and wrote it"
    );
    assert_eq!(
        [0, 1].map(|at| fencing.known(at).is_some()),
        [false, true],
        "page 1 is fenced and page 0 is left for the next call"
    );
    let fenced = CoveragePage {
        fence: later().get(),
        ..empty.clone()
    };
    assert_eq!(page(&store, 0), empty, "the unread page is unwritten");
    assert_eq!(page(&store, 1), fenced);
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Done));
    assert_eq!(
        requests.seen(),
        (opened.0 + 3, opened.1 + 2),
        "the next call read and wrote page 0 alone"
    );
    assert_eq!(page(&store, 0), fenced);

    let three = ShardRecord {
        pages: NonZeroU16::new(3).unwrap(),
        ..record()
    };
    let store = Shared::new();
    for at in [0, 2] {
        let created = store
            .clone()
            .write(&Key::Page(shard(), at), &Write::Create(empty.encode()));
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
    let (mut client, requests) = counted(&store);
    let mut fencing = Fencing::new(&three, &later(), INTERVALS).unwrap();
    let opened = requests.seen();
    assert_eq!(
        fencing.fence_all(&mut client),
        Err(Withdraw::Store(StoreError::Absent)),
        "the store lacks page 1"
    );
    assert_eq!(
        requests.seen(),
        (opened.0 + 3, opened.1),
        "the fence read the three pages of its one store call and wrote none"
    );
    for at in [0, 2] {
        assert!(fencing.known(at).is_none(), "page {at}");
        assert_eq!(page(&store, at), empty, "page {at} stands as created");
    }

    let seventeen = ShardRecord {
        pages: NonZeroU16::new(17).unwrap(),
        ..record()
    };
    for (lacking, reads) in [(0, 16), (16, 17)] {
        let store = Shared::new();
        for at in (0..17).filter(|&at| at != lacking) {
            let created = store
                .clone()
                .write(&Key::Page(shard(), at), &Write::Create(empty.encode()));
            assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
        }
        let (mut client, requests) = counted(&store);
        let mut fencing = Fencing::new(&seventeen, &later(), INTERVALS).unwrap();
        let opened = requests.seen();
        assert_eq!(
            fencing.fence_all(&mut client),
            Err(Withdraw::Store(StoreError::Absent)),
            "the store lacks page {lacking}"
        );
        assert_eq!(
            requests.seen(),
            (opened.0 + reads, opened.1),
            "the store lacks page {lacking}: page reads and page writes"
        );
    }
}

/// The page bound is held ahead of the work it bounds, at the check and at a re-read's key index. A tenure fences
/// both pages and writes one entry on page 0, so the page's index names that value. Another writer then puts two
/// entries on the page under the tenure's own fence, and the tenure's next write fails its condition and re-reads.
/// With the tenure's bound at the planted page's length (the first row) the check of the planted page passes and
/// collects the page's keys, an allocation the counter sees; the re-read's reply carries the index rebuilt for the
/// value read, and the reply rebases the tenure. With the bound one byte short (the second row) the check answers
/// `Malformed` and allocates nothing; the reply carries the index as the request held it, and the reply withdraws
/// the tenure as malformed. The third row is the second with the store's bound for one item below the tenure's
/// write: the store rejects that write on its size, the re-read that asks the page's version for the saturated
/// write carries the tenure's page bound as the other re-read does, and its reply keeps the index as the request
/// held it and withdraws the tenure as malformed.
#[test]
fn a_page_above_the_page_bound_is_refused_ahead_of_the_key_sort_and_of_the_rereads_index() {
    let malformed = Withdraw::Malformed { page: 0 };
    for (row, cap, within, rejected) in [
        ("at the bound", page_len(2), true, false),
        ("above the bound", page_len(2) - 1, false, false),
        (
            "above the bound, behind a size rejection",
            page_len(2) - 1,
            false,
            true,
        ),
    ] {
        let capped = ShardRecord {
            page_cap: NonZeroU32::new(cap as u32).unwrap(),
            ..record()
        };
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = Fencing::new(&capped, &earlier(), INTERVALS).unwrap();
        for at in 0..2 {
            assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done), "{row}");
        }
        let first = entry(0, 1, 1);
        let written = fencing.cover_page(&mut client, &[first]);
        assert_eq!(written, Ok(Progress::Done), "{row}: the tenure's write");
        let mut sibling = first;
        sibling.0[31] ^= 1;
        let planted = CoveragePage {
            fence: earlier().get(),
            saturated: false,
            entries: super::encode_entries(&[first, sibling]),
            ..CoveragePage::default()
        };
        assert_eq!(planted.encoded_len(), page_len(2), "{row}");
        let stored = stored_version(&store);
        assert_eq!(fencing.known(0).unwrap().version(), stored, "{row}");
        plant(&store, &planted);
        let version = stored_version(&store);

        let read = process(&store, &MemLog::default())
            .read::<CoveragePage>(Key::Page(shard(), 0))
            .unwrap();
        let before = crate::instrument::allocations();
        let checked = fencing.checked(0, Ok(read)).map(|read| read.is_some());
        let allocated = crate::instrument::allocations() - before;
        assert_eq!(
            checked,
            if within { Ok(true) } else { Err(malformed) },
            "{row}: the check of the planted page"
        );
        assert_eq!(
            allocated > 0,
            within,
            "{row}: the check of the planted page made {allocated} allocations"
        );

        if rejected {
            store.0.borrow_mut().limit = page_len(1) - 1;
        }
        let request = fencing.cover_begin(&[first]).unwrap().unwrap();
        let Ok(Cover::Next(reread)) = fencing.cover_end(request.run(&mut client)) else {
            panic!("{row}: the refused write asks a re-read");
        };
        assert_eq!(
            matches!(reread.op, super::Op::Reread { saturate: true }),
            rejected,
            "{row}: a size rejection asks the re-read that the saturated write follows"
        );
        let held = reread.index.of;
        assert!(
            held.is_some(),
            "{row}: the request's index names the value the tenure wrote"
        );
        let reply = reread.run(&mut client);
        assert_eq!(
            reply.index.of,
            if within { Some((version, 2)) } else { held },
            "{row}: the index the re-read's reply carries"
        );
        assert_eq!(
            fencing
                .cover_end(reply)
                .map(|cover| matches!(cover, Cover::Rebased)),
            if within { Ok(true) } else { Err(malformed) },
            "{row}: the re-read's reply"
        );
    }
}

/// REPLY-PAIRING: `cover_end` applies only the reply to the request its fencing awaits. An unsolicited re-read, the
/// reply to a request a later `cover_begin` replaced, a reply another tenure's fencing awaits, and the committed reply
/// of a second fencing of the same session over the same store at the same request count are each refused
/// `Unpaired` with the known value, the fenced count and the coverage as they were, and the awaited reply still
/// applies.
#[test]
fn a_page_reply_applies_only_to_the_request_its_fencing_awaits() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let stray = PageRequest::reread(shard(), 0).run(&mut client);
    assert_eq!(fencing.cover_end(stray).err(), Some(Withdraw::Unpaired));
    let (first, second, third) = (entry(0, 5, 9), entry(0, 12, 14), entry(0, 20, 22));
    let replaced = fencing.cover_begin(&[first]).unwrap().unwrap();
    let awaited = fencing.cover_begin(&[second]).unwrap().unwrap();
    let replaced = replaced.run(&mut client);
    assert_eq!(fencing.cover_end(replaced).err(), Some(Withdraw::Unpaired));
    let other_store = seeded();
    let mut other_client = process(&other_store, &MemLog::default());
    let mut other = fenced(&mut other_client, &later());
    let foreign = other.cover_begin(&[first]).unwrap().unwrap();
    let foreign = foreign.run(&mut other_client);
    assert_eq!(fencing.cover_end(foreign).err(), Some(Withdraw::Unpaired));
    let mut twin = fenced(&mut client, &earlier());
    let _ = twin.cover_begin(&[first]).unwrap().unwrap();
    let twin_reply = twin
        .cover_begin(&[third])
        .unwrap()
        .unwrap()
        .run(&mut client);
    let known = fencing.known(0).cloned();
    let committed = commits(&store, 0);
    assert_eq!(
        fencing.cover_end(twin_reply).err(),
        Some(Withdraw::Unpaired)
    );
    assert!(
        !page(&store, 0).entries.is_empty(),
        "the twin's write committed"
    );
    assert!(!covers(&fencing, third), "the twin's entry is not adopted");
    assert_eq!(
        fencing.known(0),
        known.as_ref(),
        "no refused reply is adopted"
    );
    assert!(fencing.complete());
    assert!(
        fencing.coverage().is_some(),
        "a refused reply latches nothing"
    );
    assert!(covers(&fencing, first) && covers(&fencing, second));
    let Ok(Cover::Next(reread)) = fencing.cover_end(awaited.run(&mut client)) else {
        panic!("the awaited write fails its condition on the later commits");
    };
    assert_eq!(commits(&store, 0), committed);
    assert!(matches!(
        fencing.cover_end(reread.run(&mut client)),
        Ok(Cover::Rebased)
    ));
    assert_eq!(
        fencing.known(0).map(|read| read.version()),
        store
            .0
            .borrow()
            .current(&Key::Page(shard(), 0))
            .map(|item| item.version),
        "the awaited re-read is adopted"
    );
}

/// `Fencing` pairs replies independently by page.
#[test]
fn each_page_awaits_its_own_request_and_a_later_request_replaces_that_of_its_page() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let (zero, one) = (entry(0, 5, 9), entry(1, 5, 9));
    let on_zero = fencing.cover_begin(&[zero]).unwrap().unwrap();
    let on_one = fencing.cover_begin(&[one]).unwrap().unwrap();
    let (reply_zero, reply_one) = (on_zero.run(&mut client), on_one.run(&mut client));
    assert!(matches!(fencing.cover_end(reply_one), Ok(Cover::Done)));
    assert!(matches!(fencing.cover_end(reply_zero), Ok(Cover::Done)));
    for (at, held) in [(0, zero), (1, one)] {
        let stored = decode_entries(&page(&store, at).entries);
        assert_eq!(stored, Some(vec![held]), "page {at}");
    }
    let (later_zero, later_one) = (entry(0, 12, 14), entry(1, 12, 14));
    let replaced = fencing.cover_begin(&[later_zero]).unwrap().unwrap();
    let awaited_one = fencing.cover_begin(&[later_one]).unwrap().unwrap();
    let _awaited_zero = fencing.cover_begin(&[entry(0, 20, 22)]).unwrap().unwrap();
    let known = fencing.known(0).cloned();
    let refused = fencing.cover_end(replaced.run(&mut client));
    assert_eq!(refused.err(), Some(Withdraw::Unpaired));
    assert_eq!(fencing.known(0), known.as_ref(), "page 0's known value");
    let applied = fencing.cover_end(awaited_one.run(&mut client));
    assert!(matches!(applied, Ok(Cover::Done)), "{applied:?}");
    let stored = decode_entries(&page(&store, 1).entries);
    assert_eq!(stored, Some(vec![one, later_one]), "page 1");
}

/// A re-read of a fenced page that shows a fence below the tenure's session at a higher version is a store
/// regression: on a client that holds no mark of the page, the step withdraws with a regression, adopts nothing and
/// acknowledges nothing. The page planted here is valid in every other respect. Behind a size rejection, on the
/// re-read ahead of the saturated write, the same page answers the same regression.
#[test]
fn a_reread_below_the_tenures_fence_withdraws_as_a_regression() {
    let store = seeded();
    let mut fencing = fenced(&mut process(&store, &MemLog::default()), &earlier());
    let known = fencing.known(0).cloned();
    let lower = CoveragePage {
        fence: below(),
        ..page(&store, 0)
    };
    plant(&store, &lower);
    let mut lane = process(&store, &MemLog::default());
    let covered = fencing.cover_page(&mut lane, &[entry(0, 5, 9)]);
    assert!(
        matches!(covered, Err(Withdraw::Store(StoreError::Regression(_)))),
        "{covered:?}"
    );
    assert_eq!(fencing.known(0), known.as_ref());
    assert!(fencing.coverage().is_none(), "the regression latches");
    let limit = Some(page_len(0));
    reread_of_a_planted_page_withdraws("rejected", &record(), limit, lower, regressed());
}

/// A re-read under the tenure's own fence that lacks an interval the tenure's acknowledged write stored is a store
/// regression, on the re-read behind a failed condition and on the one ahead of the saturated write. The reply shows
/// it to [`Fencing::shown`] ahead of the step's end. The tenure keeps its known value and withdraws, and the stored
/// page stands as the other writer left it.
#[test]
fn a_reread_that_lacks_an_acknowledged_interval_withdraws_as_a_regression() {
    for (row, limit) in [
        ("behind a failed condition", None),
        ("ahead of the saturated write", Some(page_len(1))),
    ] {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = fenced(&mut client, &earlier());
        let stored = fencing.cover_page(&mut client, &[entry(0, 1, 2)]);
        assert_eq!(stored, Ok(Progress::Done), "{row}");
        let known = fencing.known(0).cloned().unwrap();
        let weaker = CoveragePage {
            entries: Vec::new(),
            ..known.value().clone()
        };
        assert_eq!(weaker.fence, earlier().get(), "premise: the own fence");
        let write = Write::Exact {
            expect: known.version(),
            value: weaker.encode(),
        };
        let written = store.clone().write(&Key::Page(shard(), 0), &write);
        assert!(matches!(written, Outcome::Committed(_)), "{row}");
        if let Some(limit) = limit {
            store.0.borrow_mut().limit = limit;
        }
        let before = commits(&store, 0);
        let mut lane = process(&store, &MemLog::default());
        let request = fencing.cover_begin(&[entry(0, 5, 9)]).unwrap().unwrap();
        let reply = request.run(&mut lane);
        assert_eq!(fencing.shown(&reply), None, "{row}: the refused write");
        let Ok(Cover::Next(reread)) = fencing.cover_end(reply) else {
            panic!("{row}: the refused write re-reads its page");
        };
        let reply = reread.run(&mut lane);
        assert_eq!(fencing.shown(&reply), Some(regressed()), "{row}");
        let ended = fencing.cover_end(reply);
        assert!(
            matches!(ended, Err(answer) if answer == regressed()),
            "{row}: {ended:?}"
        );
        assert_eq!(fencing.known(0), Some(&known), "{row}");
        assert!(fencing.coverage().is_none(), "{row}: the answer latches");
        assert_eq!(
            (commits(&store, 0), page(&store, 0)),
            (before, weaker),
            "{row}"
        );
    }
}

/// The re-read behind a coverage write that failed its condition refuses a page that reads saturated and holds
/// entries, as the fence of a tenure's start does: the tenure withdraws as malformed, keeps the page's known value,
/// adopts nothing of the page and commits no write. The page is planted under the tenure's own fence and read through
/// a client that holds no mark of the page. Planted one fence below the tenure's session, the same page answers a
/// store regression ahead of the form check, which a case of its own holds.
#[test]
fn a_reread_of_a_saturated_page_that_holds_entries_withdraws_as_malformed() {
    let planted = saturated_with_an_entry(earlier().get());
    let malformed = Withdraw::Malformed { page: 0 };
    reread_of_a_planted_page_withdraws("own fence", &record(), None, planted, malformed);
}

/// A re-read under the tenure's own fence that shows page 0 in format 1, behind the tenure's fence write of it in
/// format 2. No build writes such a page, and the case plants it. Where the page reads saturated, which the table
/// of the formats refuses in a shard of two pages, the tenure withdraws with the table's refusal, ahead of the
/// page's form, as its fence would (row one). Where the page is empty, which the table takes, the page breaks the
/// successor rule over the known value, whose format it does not name, and the tenure answers the regression of a
/// page that fails to show its fence write (row two). So no re-read makes a page of format 1 the basis of a
/// tenure's next write, the saturated page behind a size rejection among them. Each row runs both roads to a
/// re-read and leaves the known value, the stored page and both pages' commit counts as they were. A re-read that
/// asked the page's form alone would take row one's page as the page's saturation, and a successor rule that
/// compared no format would take row two's page as the basis of the write that follows.
#[test]
fn a_reread_of_a_format_1_page_under_the_own_fence_is_refused_by_the_table_or_as_a_regression() {
    let rows = [
        (
            "refused by the table",
            true,
            Withdraw::Placement { page: 0 },
        ),
        ("taken by the table", false, regressed()),
    ];
    for (row, saturated, answer) in rows {
        for (road, limit) in [
            ("failed condition", None),
            ("size rejection", Some(page_len(0))),
        ] {
            let planted = CoveragePage {
                fence: earlier().get(),
                saturated,
                entries: Vec::new(),
                format: PageFormat::Prefix,
            };
            let row = format!("{row}, {road}");
            reread_of_a_planted_page_withdraws(&row, &record(), limit, planted, answer);
        }
    }
}

/// One fence below the session of the tenure that fences in the re-read cases.
fn below() -> u64 {
    earlier().get() - 1
}

/// A page 0 under `fence`, valid in every other respect, that holds one entry. No case that plants the page, or its
/// saturated form, holds or writes the entry's versions, so a held coverage that took them from the page shows it.
fn with_an_entry(fence: u64) -> CoveragePage {
    CoveragePage {
        fence,
        saturated: false,
        entries: super::encode_entries(&[entry(0, 12, 13)]),
        ..CoveragePage::default()
    }
}

/// The page of [`with_an_entry`] that also reads saturated, which the form check refuses.
fn saturated_with_an_entry(fence: u64) -> CoveragePage {
    CoveragePage {
        saturated: true,
        ..with_an_entry(fence)
    }
}

/// The store regression that a fencing answers for page 0.
fn regressed() -> Withdraw {
    let page = Key::Page(shard(), 0);
    Withdraw::Store(StoreError::Regression(Regression::Value(page)))
}

/// Writes `planted` as page 0 by an exact-version write on the version the store double holds, which then holds it.
fn plant(store: &Shared, planted: &CoveragePage) {
    let write = Write::Exact {
        expect: stored_version(store),
        value: planted.encode(),
    };
    assert!(matches!(
        store.clone().write(&Key::Page(shard(), 0), &write),
        Outcome::Committed(_)
    ));
    assert_eq!(page(store, 0), *planted);
}

/// The version of page 0 that the store double holds.
fn stored_version(store: &Shared) -> Version {
    let store = store.0.borrow();
    store.current(&Key::Page(shard(), 0)).unwrap().version
}

/// The two roads to a re-read, each with the store's size limit that takes it where the store holds another version
/// than the fencing knows: one that admits the coverage write, which then fails its condition, and one below every
/// page that holds an entry, under which the store rejects the write for its size.
fn roads() -> [(&'static str, usize); 2] {
    [
        ("failed condition", ITEM_LIMIT),
        ("size rejection", page_len(0)),
    ]
}

/// Runs a serving tenure's re-read of page 0 over a planted page and holds what it leaves. A fencing of `record`
/// fences both pages under one session and `planted` is written as page 0 behind it. Under `limit`, a size limit below
/// the coverage write's page that the store takes behind the plant, the re-read is the one behind a size rejection,
/// and with none the one behind a failed condition. The rest is [`reread_withdraws`], under a fencing that holds no
/// entry.
fn reread_of_a_planted_page_withdraws(
    row: &str,
    record: &ShardRecord,
    limit: Option<usize>,
    planted: CoveragePage,
    answer: Withdraw,
) {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = Fencing::new(record, &earlier(), INTERVALS).unwrap();
    for at in 0..record.pages.get() {
        assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done));
    }
    let known = fencing.known(0).unwrap().version();
    assert_eq!(known, stored_version(&store), "{row}");
    plant(&store, &planted);
    if let Some(limit) = limit {
        store.0.borrow_mut().limit = limit;
    }
    reread_withdraws(row, record, &store, fencing, &[], answer);
}

/// Runs a coverage write of page 0 by `fencing`, a serving tenure's fencing of `record` whose coverage holds
/// `entries`, through a client that holds no mark of the page, and holds what the write's re-read leaves. Where the
/// store's size limit is below the write's page, the store rejects the write for its size and the re-read is the one
/// ahead of the saturated write; otherwise the store holds another version than the fencing knows, and the write
/// fails its condition and re-reads. The write answers `Err(answer)`, whole, behind two requests, the exact write of
/// page 0 on the known version and then a read of page 0. The page's known value is as it was and the client that
/// read is not withdrawn. A further cover, for page 1, returns the same answer from the latch with no request. Behind
/// each of the two calls the fencing answers no coverage and its held coverage equals that of a fencing which holds
/// `entries` and the write's own entry alone. The stored page and both pages' commit counts are as they were.
fn reread_withdraws(
    row: &str,
    record: &ShardRecord,
    store: &Shared,
    mut fencing: Fencing,
    entries: &[Entry],
    answer: Withdraw,
) {
    let key = Key::Page(shard(), 0);
    let known = fencing.known(0).cloned().unwrap();
    let stored = (stored_version(store), page(store, 0));
    let before = [commits(store, 0), commits(store, 1)];
    let covered = entry(0, 5, 9);
    let mut held = Fencing::new(record, &earlier(), INTERVALS).unwrap();
    for &entry in entries {
        held.hold(entry);
    }
    held.hold(covered);
    let latched = |fencing: &Fencing, call: &str| {
        assert!(
            fencing.coverage().is_none(),
            "{row}: withdrawn behind {call}"
        );
        assert_eq!(
            fencing.partial(),
            held.partial(),
            "{row}: the held coverage behind {call}"
        );
    };
    let trace = Recorder::new(store);
    let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
    assert_eq!(
        fencing.cover_page(&mut lane, &[covered]),
        Err(answer),
        "{row}: the re-read of the stored page"
    );
    assert!(
        matches!(
            trace.take()[..],
            [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
                if [written, read] == [key; 2] && expect == known.version()
        ),
        "{row}: the store received the coverage write and then its re-read alone"
    );
    assert!(!lane.withdrawn(), "{row}: the answer is the fencing's");
    assert_eq!(fencing.known(0), Some(&known), "{row}");
    latched(&fencing, "the refusal");
    assert_eq!(
        fencing.cover_page(&mut lane, &[entry(1, 5, 9)]),
        Err(answer),
        "{row}: latched for the other page"
    );
    assert!(trace.take().is_empty(), "{row}: the latch asks no request");
    latched(&fencing, "the latched call");
    assert_eq!((stored_version(store), page(store, 0)), stored, "{row}");
    assert_eq!(
        [commits(store, 0), commits(store, 1)],
        before,
        "{row}: no page is written"
    );
}

/// Runs `fencing`'s coverage write of `covered` through `lane` and, behind the write's refusal, the re-read of its
/// page, with `between` run once the write is refused and ahead of the re-read. Returns the re-read's reply as the
/// fencing awaits it, with nothing of it applied, so a case judges it by [`Fencing::shown`] and then applies it. The
/// refused write shows no evidence.
fn refused_then_reread<S: Store>(
    row: &str,
    fencing: &mut Fencing,
    lane: &mut Client<S, MemLog>,
    covered: Entry,
    between: impl FnOnce(),
) -> PageReply {
    let write = fencing.cover_begin(&[covered]).unwrap().unwrap();
    let written = write.run(lane);
    assert_eq!(fencing.shown(&written), None, "{row}: the refused write");
    let Ok(Cover::Next(reread)) = fencing.cover_end(written) else {
        panic!("{row}: the refused write re-reads its page");
    };
    between();
    reread.run(lane)
}

/// A re-read of a fenced page one fence below the tenure's session is a store regression where the page's encoding
/// exceeds the page bound: the fence is tested ahead of the form check. The page holds two entries of two keys of
/// page 0 under a bound of one entry and is valid in every other respect.
#[test]
fn a_reread_of_an_oversized_page_below_the_fence_withdraws_as_a_regression() {
    let mut sibling = entry(0, 1, 1);
    sibling.0[31] ^= 1;
    assert_eq!(page_of(&sibling.0, record().pages), 0);
    let capped = ShardRecord {
        page_cap: NonZeroU32::new(page_len(1) as u32).unwrap(),
        ..record()
    };
    let planted = CoveragePage {
        fence: below(),
        saturated: false,
        entries: super::encode_entries(&[entry(0, 1, 1), sibling]),
        ..CoveragePage::default()
    };
    reread_of_a_planted_page_withdraws("oversized", &capped, None, planted, regressed());
}

/// A re-read of a fenced page one fence below the tenure's session is a store regression where the page's entry
/// bytes do not decode (row one), where its one entry names a key of another page (row two) and where its one entry
/// holds an interval whose low bound is above its high bound (row three): the fence is tested ahead of the form check.
#[test]
fn a_reread_of_an_undecodable_or_misplaced_page_below_the_fence_withdraws_as_a_regression() {
    let mut inverted = super::encode_entries(&[entry(0, 1, 1)]);
    inverted[32] = 2;
    assert_eq!(decode_entries(&inverted), None);
    for (row, entries) in [
        ("undecodable", vec![0; 47]),
        ("misplaced", super::encode_entries(&[entry(1, 1, 1)])),
        ("inverted", inverted),
    ] {
        let planted = CoveragePage {
            fence: below(),
            saturated: false,
            entries,
            ..CoveragePage::default()
        };
        reread_of_a_planted_page_withdraws(row, &record(), None, planted, regressed());
    }
}

/// A re-read of a fenced page one fence below the tenure's session is a store regression where the page holds more
/// intervals of one key than the tenure's interval bound: the fence is tested ahead of the form check. The page holds
/// one interval more than the bound and is valid in every other respect.
#[test]
fn a_reread_of_a_page_past_the_interval_bound_below_the_fence_withdraws_as_a_regression() {
    let intervals: Vec<Entry> = (0..=INTERVALS as u64)
        .map(|at| entry(0, 2 * at + 1, 2 * at + 1))
        .collect();
    let planted = CoveragePage {
        fence: below(),
        saturated: false,
        entries: super::encode_entries(&intervals),
        ..CoveragePage::default()
    };
    reread_of_a_planted_page_withdraws("past the bound", &record(), None, planted, regressed());
}

/// A re-read of a fenced page one fence below the tenure's session is a store regression where the page reads
/// saturated and holds an entry: the fence is tested ahead of the form check. Under the tenure's own fence the same
/// page refuses as malformed, which `a_reread_of_a_saturated_page_that_holds_entries_withdraws_as_malformed` holds.
/// A second row plants the same page under the fence of an activated session of the generation before, a fence that
/// an earlier tenure could have written, and holds the same regression.
#[test]
fn a_reread_of_a_saturated_page_that_holds_entries_below_the_fence_withdraws_as_a_regression() {
    let planted = saturated_with_an_entry(below());
    let second = saturated_with_an_entry(session_at(2, 0).get());
    assert!(Session::is_activated(second.fence));
    reread_of_a_planted_page_withdraws("saturated", &record(), None, planted, regressed());
    reread_of_a_planted_page_withdraws("an earlier tenure", &record(), None, second, regressed());
}

/// The re-read behind a size rejection, the one ahead of the saturated write, takes the fence's test and the form
/// check in the same order as the re-read behind a failed condition. A page that reads saturated and holds an entry
/// refuses as malformed under the tenure's own fence (row one), so the form check stands on this road too, and
/// answers a store regression one fence below the tenure's session (row two). The saturated write commits under
/// neither row.
#[test]
fn a_reread_behind_a_size_rejection_refuses_a_saturated_page_that_holds_entries() {
    let malformed = Withdraw::Malformed { page: 0 };
    for (row, fence, answer) in [
        ("own fence", earlier().get(), malformed),
        ("one fence below", below(), regressed()),
    ] {
        let planted = saturated_with_an_entry(fence);
        reread_of_a_planted_page_withdraws(row, &record(), Some(page_len(0)), planted, answer);
    }
}

/// A serving tenure over a store that lost its coverage: a fencing of `earlier` fences both pages through one client,
/// and its coverage write of one entry of page 0 through that client is acknowledged and never applies. The fencing
/// knows the page one version above the stored one, with the entry in it, and the stored page holds no entry. Returns
/// the fencing and the lost entry.
fn fenced_over_a_lost_write(store: &Shared) -> (Fencing, Entry) {
    let mut client = process(store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let lost = entry(0, 1, 2);
    store.schedule(Arm::LostWrite);
    assert_eq!(fencing.cover_page(&mut client, &[lost]), Ok(Progress::Done));
    let known = fencing.known(0).unwrap();
    assert_eq!(Some(known.version()), stored_version(store).next());
    assert_eq!(known.value().entries, super::encode_entries(&[lost]));
    assert!(page(store, 0).entries.is_empty());
    (fencing, lost)
}

/// A re-read under the tenure's own fence and valid in form that shows the page below the version the tenure knows is a
/// store regression. Here the store lost a coverage write that it acknowledged. Behind a failed condition (row one) a
/// tenure that took the page as its next write basis would go on over a stored page that lacks the entry, and behind a
/// size rejection (row two) its saturated write would commit with the loss unnamed. The client of the re-read holds no
/// mark of the page, so the answer is the fencing's.
#[test]
fn a_reread_below_the_known_version_withdraws_as_a_regression() {
    for (road, limit) in roads() {
        let store = seeded();
        let (fencing, lost) = fenced_over_a_lost_write(&store);
        store.0.borrow_mut().limit = limit;
        reread_withdraws(road, &record(), &store, fencing, &[lost], regressed());
    }
}

/// A re-read one fence below the tenure's session at exactly the version the tenure knows is a store regression: the
/// fence is tested whatever the version. The store lost the tenure's write of that version, and the lower-fence page
/// then committed at it. The page reads saturated and holds an entry, so the fence test alone answers the regression:
/// past it the form check refuses the page as malformed, ahead of the compare with the known page. The road is the one
/// behind a size rejection, since a write on the version the store holds passes its condition.
#[test]
fn a_reread_below_the_fence_at_the_known_version_withdraws_as_a_regression() {
    let store = seeded();
    let (fencing, lost) = fenced_over_a_lost_write(&store);
    plant(&store, &saturated_with_an_entry(below()));
    assert_eq!(fencing.known(0).unwrap().version(), stored_version(&store));
    store.0.borrow_mut().limit = page_len(0);
    let row = "at the known version";
    reread_withdraws(row, &record(), &store, fencing, &[lost], regressed());
}

/// A re-read at exactly the version the tenure knows, under the tenure's own fence and valid in form, is a store
/// regression where the page differs from the known one: under the store's contract one version holds one value. Here
/// the store lost a coverage write that it acknowledged. A first coverage write is held with its reply unknown, a
/// second, which repeats the first's entry beside its own, is acknowledged and lost, and a third fails its condition.
/// The first commits between that failure and the re-read, at the version of the lost write and without the lost entry.
/// The tenure keeps the page it knew, and a further cover is answered from the latch with no request. The client that
/// fenced the pages carries every request, and its mark, which holds the page's version and fence, admits the page.
///
/// That page lacks an entry the known page holds, so the successor rule refuses it as well. The second row shows the
/// compare at the known version by itself, on each road: the store loses the tenure's write, refuses the next one and
/// then takes a page that holds the known entry and one more, at the version of the lost write. That page keeps the
/// successor rule over the known one. Behind a size rejection no saturated write commits. The row runs a second time
/// on each road with a lost write of two entries, and the page the store then takes holds those two entries in the
/// other order: the blocked set, the entry count and the saturation of the known page, in other bytes. A compare of
/// the entry count and the saturation in place of the page's value takes that page. In each run the reply shows the
/// regression to [`Fencing::shown`] ahead of the step that answers it.
///
/// The third row shows the compare by the saturation alone, behind a size rejection: the store goes back to what it
/// held ahead of the tenure's fence and takes, at the version of the fence write, the fence write's page with its
/// saturation set. That page holds the known page's entries, none, and keeps the successor rule over it. A write on
/// the version the store holds would pass its condition, so the store's size limit alone refuses the coverage write.
#[test]
fn a_reread_at_the_known_version_that_differs_from_the_known_page_withdraws_as_a_regression() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let (held, lost) = (entry(0, 12, 13), entry(0, 1, 2));
    store.schedule(Arm::Hold);
    assert_eq!(
        fencing.cover_page(&mut client, &[held]),
        Ok(Progress::Unresolved)
    );
    store.schedule(Arm::LostWrite);
    assert_eq!(
        fencing.cover_page(&mut client, &[held, lost]),
        Ok(Progress::Done)
    );
    let known = fencing.known(0).cloned().unwrap();
    assert_eq!(Some(known.version()), stored_version(&store).next());
    let (committed, asked) = (commits(&store, 0), store.0.borrow().asked());
    let third = fencing.cover_begin(&[entry(0, 5, 9)]).unwrap().unwrap();
    let third = third.run(&mut client);
    let refused = Err(StoreError::Refused(Refusal::Condition));
    assert!(
        matches!(&third.answer, Answer::Written { written, .. } if *written == refused),
        "the third write fails its condition and is not rejected for its size: {:?}",
        third.answer
    );
    let Ok(Cover::Next(reread)) = fencing.cover_end(third) else {
        panic!("the third write fails its condition on the version the store holds");
    };
    assert_eq!(store.release(), [Outcome::Committed(known.version())]);
    let first = CoveragePage {
        entries: super::encode_entries(&[held]),
        ..*known.value()
    };
    assert_eq!(page(&store, 0), first);
    assert_ne!(
        &first,
        known.value(),
        "the stored page lacks the lost entry"
    );
    let reread = reread.run(&mut client);
    let own = earlier().get();
    assert!(
        matches!(&reread.answer, Answer::Reread { saturate: false, read: Ok(read) } if read.value().fence == own
            && (read.version(), read.value()) == (known.version(), &first)),
        "the re-read returns the held write's page at the known version under the session's fence: {:?}",
        reread.answer
    );
    let answer = fencing.cover_end(reread);
    assert_eq!(
        answer.as_ref().err(),
        Some(&regressed()),
        "the re-read of the stored page answers {answer:?}"
    );
    assert_eq!(fencing.known(0), Some(&known));
    assert!(fencing.complete() && fencing.coverage().is_none());
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(1, 5, 9)]),
        Err(regressed()),
        "a further cover, for page 1, is answered from the latch"
    );
    assert_eq!(fencing.known(0), Some(&known), "behind the latched cover");
    assert!(fencing.coverage().is_none(), "behind the latched cover");
    assert_eq!(
        (commits(&store, 0), store.0.borrow().asked()),
        (committed + 1, asked + 2),
        "the held write alone commits, and the latched cover sends no request"
    );
    assert!(!client.withdrawn(), "the answer is the fencing's");

    let rows = [false, true].into_iter();
    for (reversed, (road, limit)) in rows.flat_map(|row| roads().map(|road| (row, road))) {
        let row = if reversed {
            "two entries reversed"
        } else {
            "an entry more"
        };
        let road = &format!("{road}, {row}");
        let acknowledged: &[Entry] = if reversed { &[lost, held] } else { &[lost] };
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = fenced(&mut client, &earlier());
        store.schedule(Arm::LostWrite);
        assert_eq!(
            fencing.cover_page(&mut client, acknowledged),
            Ok(Progress::Done),
            "{road}"
        );
        let known = fencing.known(0).cloned().unwrap();
        let lost_at = stored_version(&store).next();
        assert_eq!(Some(known.version()), lost_at, "{road}");
        store.0.borrow_mut().limit = limit;
        let write = fencing.cover_begin(&[entry(0, 5, 9)]).unwrap().unwrap();
        let write = write.run(&mut client);
        let saturating = limit < ITEM_LIMIT;
        let refused = Err(StoreError::Refused(if saturating {
            Refusal::Rejected
        } else {
            Refusal::Condition
        }));
        assert!(
            matches!(&write.answer, Answer::Written { written, .. } if *written == refused),
            "{road}: the coverage write: {:?}",
            write.answer
        );
        let Ok(Cover::Next(reread)) = fencing.cover_end(write) else {
            panic!("{road}: the refused write re-reads its page");
        };
        let mut stored = decode_entries(&known.value().entries).unwrap();
        if reversed {
            stored.reverse();
        } else {
            stored.push(held);
        }
        let planted = CoveragePage {
            entries: super::encode_entries(&stored),
            ..*known.value()
        };
        assert_eq!(
            planted.succeeds(known.value()),
            Ok(()),
            "{road}: premise, the planted page keeps the successor rule over the known page"
        );
        assert_eq!(
            (stored.len(), known.value().succeeds(&planted).is_ok()),
            (2, reversed),
            "{road}: premise, the reversed page holds the known page's two entries and blocks no more than it"
        );
        assert_ne!(&planted, known.value(), "{road}");
        store.0.borrow_mut().limit = ITEM_LIMIT;
        plant(&store, &planted);
        store.0.borrow_mut().limit = limit;
        assert_eq!(stored_version(&store), known.version(), "{road}");
        let (committed, asked) = (commits(&store, 0), store.0.borrow().asked());
        let reread = reread.run(&mut client);
        assert!(
            matches!(&reread.answer, Answer::Reread { saturate, read: Ok(read) } if *saturate == saturating
                && read.value().fence == own
                && (read.version(), read.value()) == (known.version(), &planted)),
            "{road}: the re-read returns the planted page at the known version under the session's fence: {:?}",
            reread.answer
        );
        assert_eq!(
            fencing.shown(&reread),
            Some(regressed()),
            "{road}: the reply shows the regression ahead of its step"
        );
        let answer = fencing.cover_end(reread);
        assert_eq!(
            answer.as_ref().err(),
            Some(&regressed()),
            "{road}: the re-read of the planted page answers {answer:?}"
        );
        assert_eq!(fencing.known(0), Some(&known), "{road}");
        assert!(fencing.complete() && fencing.coverage().is_none(), "{road}");
        let mut holds = unfenced(&earlier());
        for &covered in acknowledged.iter().chain(&[entry(0, 5, 9)]) {
            holds.hold(covered);
        }
        assert_eq!(
            fencing.partial(),
            holds.partial(),
            "{road}: the refused page gives the held coverage none of its entries, and no saturation"
        );
        assert_eq!(
            fencing.cover_page(&mut client, &[entry(1, 5, 9)]),
            Err(regressed()),
            "{road}: a further cover, for page 1, is answered from the latch"
        );
        assert_eq!(fencing.known(0), Some(&known), "{road}: behind the latch");
        assert!(fencing.coverage().is_none(), "{road}: behind the latch");
        assert_eq!(
            fencing.partial(),
            holds.partial(),
            "{road}: the held coverage behind the latch"
        );
        assert_eq!(
            (commits(&store, 0), store.0.borrow().asked()),
            (committed, asked + 1),
            "{road}: no write follows the re-read, a saturated one among them, and the latched cover sends no request"
        );
        assert_eq!(page(&store, 0), planted, "{road}");
        assert!(!client.withdrawn(), "{road}: the answer is the fencing's");
    }

    let store = seeded();
    let unfenced_store = store.0.borrow().clone();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let known = fencing.known(0).cloned().unwrap();
    *store.0.borrow_mut() = unfenced_store;
    let planted = CoveragePage {
        saturated: true,
        ..known.value().clone()
    };
    plant(&store, &planted);
    assert_eq!(
        (stored_version(&store), planted.succeeds(known.value())),
        (known.version(), Ok(())),
        "premise: the planted page stands at the known version and keeps the successor rule over the known page"
    );
    assert!(known.value().entries.is_empty() && !known.value().saturated);
    store.0.borrow_mut().limit = page_len(0);
    let (committed, asked) = (commits(&store, 0), store.0.borrow().asked());
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(0, 5, 9)]),
        Err(regressed()),
        "the re-read of the page that differs in its saturation alone"
    );
    assert_eq!(fencing.known(0), Some(&known));
    assert_eq!(
        (commits(&store, 0), store.0.borrow().asked()),
        (committed, asked + 2),
        "the rejected write and its re-read alone reach the store, and no saturated write commits"
    );
    assert_eq!(page(&store, 0), planted);
    assert!(!client.withdrawn(), "the answer is the fencing's");
}

/// Two awaited re-reads come back in one job, and the job's owner ends it at the first refused reply. Page 0 reads
/// saturated and holds an entry under the tenure's own fence, and its step refuses it as malformed. Page 1 comes back
/// behind it under the own fence and valid in form, at the version the tenure knows, with the known page's entry and
/// one more: the store lost the tenure's acknowledged write of that version and took another page at it. That reply
/// is never applied, so [`Fencing::shown`] alone judges it, and it names page 1's regression as the step would, since
/// one version holds one value. The page keeps the successor rule over the known one, so a `shown` that asked the
/// successor rule alone answers none. The fencing keeps page 0's refusal as its answer and both pages' known values,
/// page 1 still awaits its re-read, and no request follows the two re-reads. The client that fenced the pages carries
/// every request, and its mark, which holds a page's version and fence, admits both pages.
#[test]
fn a_reread_at_the_known_version_behind_a_malformed_one_shows_its_regression() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let lost = entry(1, 1, 2);
    store.schedule(Arm::LostWrite);
    assert_eq!(fencing.cover_page(&mut client, &[lost]), Ok(Progress::Done));
    let known = [0, 1].map(|at| fencing.known(at).cloned().unwrap());
    let key = Key::Page(shard(), 1);
    let stored = store.0.borrow().current(&key).unwrap().version;
    assert_eq!(
        stored.next(),
        Some(known[1].version()),
        "premise: the store acknowledged page 1's write and holds the version below it"
    );
    let other = CoveragePage {
        entries: super::encode_entries(&[lost, entry(1, 12, 13)]),
        ..known[1].value().clone()
    };
    assert_eq!(
        (other.fence, other.succeeds(known[1].value())),
        (earlier().get(), Ok(())),
        "premise: the other page holds the own fence and keeps the successor rule over the known page"
    );
    let write = Write::Exact {
        expect: stored,
        value: other.encode(),
    };
    assert_eq!(
        store.clone().write(&key, &write),
        Outcome::Committed(known[1].version()),
        "the other page commits at the known version"
    );
    plant(&store, &saturated_with_an_entry(earlier().get()));
    store.0.borrow_mut().limit = page_len(0);
    let writes = [0, 1].map(|at| fencing.cover_begin(&[entry(at, 5, 9)]).unwrap().unwrap());
    let mut rereads = Vec::new();
    for reply in PageRequest::run_all(writes.into(), &mut client) {
        let Ok(Cover::Next(reread)) = fencing.cover_end(reply) else {
            panic!("each write is rejected for its size and re-reads its page");
        };
        rereads.push(reread);
    }
    let before = (commits(&store, 0), commits(&store, 1));
    let asked = store.0.borrow().asked();
    let mut replies = PageRequest::run_all(rereads, &mut client).into_iter();
    let (first, second) = (replies.next().unwrap(), replies.next().unwrap());
    assert!(
        matches!(&second.answer, Answer::Reread { saturate: true, read: Ok(read) }
            if (read.version(), read.value()) == (known[1].version(), &other)),
        "page 1's re-read returns the other page at the known version: {:?}",
        second.answer
    );
    let malformed = Withdraw::Malformed { page: 0 };
    assert_eq!(
        fencing.shown(&first),
        None,
        "a malformed page shows no regression"
    );
    assert_eq!(fencing.cover_end(first).err(), Some(malformed));
    let regression = StoreError::Regression(Regression::Value(key));
    assert_eq!(
        fencing.shown(&second),
        Some(Withdraw::Store(regression)),
        "the reply behind the refused one shows page 1's regression"
    );
    assert_eq!([0, 1].map(|at| fencing.known(at).cloned().unwrap()), known);
    assert!(fencing.coverage().is_none(), "the first refusal latches");
    assert_eq!(
        fencing.cover_reread(1).err(),
        Some(malformed),
        "the first refusal stays the fencing's answer"
    );
    assert_eq!(
        fencing.shown(&second),
        Some(Withdraw::Store(regression)),
        "page 1 still awaits the reply"
    );
    assert_eq!(
        (
            commits(&store, 0),
            commits(&store, 1),
            store.0.borrow().asked()
        ),
        (before.0, before.1, asked + 2),
        "the two re-reads alone reach the store behind the writes"
    );
    assert!(!client.withdrawn(), "the answers are the fencing's");
}

/// A re-read at exactly the version the tenure knows that returns the known page, byte for byte, is no regression on
/// either road: the reply shows none to [`Fencing::shown`] and its step takes it. A tenure that refused every page at
/// its known version would withdraw over a store that kept its contract.
///
/// Behind a failed condition the page is one that a held write of the tenure committed. A first coverage write is
/// held with its reply unknown, its repeat is acknowledged and lost, and a third write fails its condition. The held
/// write then commits, at the version of the lost one and with its bytes, and the third write's re-read returns that
/// page: the step answers a rebase with the known read as it was, no request follows, and the next write commits on
/// that basis. The client that fenced the pages carries every request.
///
/// Behind a size rejection the store rejects the write ahead of its condition, so the re-read returns the page the
/// tenure's acknowledged write committed: the step answers the saturated write, exact on the known version, which
/// alone follows and commits.
///
/// The equal read is adopted and not passed over: the known page now comes from a re-read and no longer from the
/// acknowledged write, so [`Fencing::acknowledged_blocks`] holds for the held entry up to the step and for no entry
/// of the page behind it, until the next write commits. The two reads compare equal, so that answer alone tells an
/// adoption from a step that kept the basis it had.
#[test]
fn a_reread_at_the_known_version_that_equals_the_known_page_is_taken() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let held = entry(0, 12, 13);
    store.schedule(Arm::Hold);
    assert_eq!(
        fencing.cover_page(&mut client, &[held]),
        Ok(Progress::Unresolved)
    );
    store.schedule(Arm::LostWrite);
    assert_eq!(fencing.cover_page(&mut client, &[held]), Ok(Progress::Done));
    let known = fencing.known(0).cloned().unwrap();
    assert_eq!(Some(known.version()), stored_version(&store).next());
    let covered = entry(0, 5, 9);
    let row = "behind a failed condition";
    let reply = refused_then_reread(row, &mut fencing, &mut client, covered, || {
        assert_eq!(store.release(), [Outcome::Committed(known.version())]);
    });
    assert!(
        matches!(&reply.answer, Answer::Reread { saturate: false, read: Ok(read) } if *read == known),
        "{row}: the re-read returns the held write's page, which is the known read: {:?}",
        reply.answer
    );
    assert_eq!(fencing.shown(&reply), None, "{row}: as evidence");
    let (committed, asked) = (commits(&store, 0), store.0.borrow().asked());
    let acknowledged = fencing.acknowledged_blocks(held);
    let applied = fencing.cover_end(reply);
    assert!(matches!(applied, Ok(Cover::Rebased)), "{row}: {applied:?}");
    assert_eq!(
        (acknowledged, fencing.acknowledged_blocks(held)),
        (true, false),
        "{row}: the step adopts the equal read, which no write of the tenure acknowledged"
    );
    assert_eq!(fencing.known(0), Some(&known), "{row}");
    assert!(fencing.coverage().is_some(), "{row}: the tenure serves on");
    assert_eq!(
        (commits(&store, 0), store.0.borrow().asked()),
        (committed, asked),
        "{row}: no request follows the re-read"
    );
    assert_eq!(
        fencing.cover_page(&mut client, &[covered]),
        Ok(Progress::Done),
        "{row}"
    );
    assert_eq!(
        (
            fencing.known(0).map(|read| read.version()),
            commits(&store, 0)
        ),
        (known.version().next(), committed + 1),
        "{row}: the next write commits on the known version"
    );

    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    assert_eq!(fencing.cover_page(&mut client, &[held]), Ok(Progress::Done));
    let known = fencing.known(0).cloned().unwrap();
    assert_eq!(known.version(), stored_version(&store));
    store.0.borrow_mut().limit = page_len(0);
    let trace = Recorder::new(&store);
    let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
    let row = "behind a size rejection";
    let reply = refused_then_reread(row, &mut fencing, &mut lane, covered, || {});
    assert!(
        matches!(&reply.answer, Answer::Reread { saturate: true, read: Ok(read) } if *read == known),
        "{row}: the re-read returns the known read: {:?}",
        reply.answer
    );
    assert_eq!(fencing.shown(&reply), None, "{row}: as evidence");
    let acknowledged = fencing.acknowledged_blocks(held);
    let Ok(Cover::Next(saturating)) = fencing.cover_end(reply) else {
        panic!("{row}: the step answers the saturated write");
    };
    assert_eq!(
        (acknowledged, fencing.acknowledged_blocks(held)),
        (true, false),
        "{row}: the step adopts the equal read ahead of the saturated write"
    );
    assert_eq!(fencing.known(0), Some(&known), "{row}");
    let key = Key::Page(shard(), 0);
    assert!(
        matches!(
            trace.take()[..],
            [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
                if [written, read] == [key; 2] && expect == known.version()
        ),
        "{row}: the store received the rejected write and then its re-read"
    );
    let applied = fencing.cover_end(saturating.run(&mut lane));
    assert!(matches!(applied, Ok(Cover::Done)), "{row}: {applied:?}");
    assert!(
        matches!(
            trace.take()[..],
            [Request::Write(written, Write::Exact { expect, .. })]
                if written == key && expect == known.version()
        ),
        "{row}: the saturated write alone follows, exact on the known version"
    );
    assert!(page(&store, 0).saturated, "{row}");
}

/// A re-read under the tenure's own fence that returns the known page's bytes below the version of an acknowledged
/// write is a store regression for the version alone, on each road. The tenure commits one entry of page 0 and
/// repeats the write, and the store acknowledges the repeat one version above the stored page and loses it: the page
/// the tenure knows and the page the store holds are one value at two versions, so the stored page keeps the
/// successor rule over the known one. A client with no mark of the page carries the next write and its re-read. The
/// reply shows the regression to [`Fencing::shown`] and answers it when applied; the fencing keeps its known read
/// and withdraws, and no write follows the re-read.
///
/// A reply of an obsolete step shows nothing, whatever page it holds. Ahead of the repeat the tenure re-reads the
/// committed page and keeps the reply unapplied. Behind the repeat that saved reply and the awaited one hold one
/// read, below the known version, while a re-read of the page is in flight: the awaited reply shows the regression
/// and the saved one none, since its page was the known one when its step was asked.
#[test]
fn a_reread_of_the_known_page_below_the_version_of_an_acknowledged_write_withdraws_as_a_regression()
{
    for (road, limit) in roads() {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = fenced(&mut client, &earlier());
        let covered = entry(0, 1, 2);
        assert_eq!(
            fencing.cover_page(&mut client, &[covered]),
            Ok(Progress::Done),
            "{road}"
        );
        let committed = fencing.known(0).cloned().unwrap();
        let obsolete = fencing.cover_reread(0).unwrap().unwrap().run(&mut client);
        assert!(
            matches!(&obsolete.answer, Answer::Reread { read: Ok(read), .. } if *read == committed),
            "{road}: premise, the saved reply holds the committed read: {:?}",
            obsolete.answer
        );
        store.schedule(Arm::LostWrite);
        assert_eq!(
            fencing.cover_page(&mut client, &[covered]),
            Ok(Progress::Done),
            "{road}: the repeat"
        );
        let known = fencing.known(0).cloned().unwrap();
        assert_eq!(
            (Some(known.version()), known.value(), stored_version(&store)),
            (
                committed.version().next(),
                committed.value(),
                committed.version()
            ),
            "{road}: premise, the repeat is acknowledged one version above the stored page with the same value"
        );
        assert_eq!(&page(&store, 0), committed.value(), "{road}");
        store.0.borrow_mut().limit = limit;
        let before = [commits(&store, 0), commits(&store, 1)];
        let trace = Recorder::new(&store);
        let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
        let reply = refused_then_reread(road, &mut fencing, &mut lane, entry(0, 5, 9), || {});
        assert!(
            matches!(&reply.answer, Answer::Reread { read: Ok(read), .. } if *read == committed),
            "{road}: the re-read returns the committed read, one version below the known one: {:?}",
            reply.answer
        );
        assert_eq!(
            (fencing.shown(&reply), fencing.shown(&obsolete)),
            (Some(regressed()), None),
            "{road}: as evidence, the awaited reply and the saved one of an obsolete step"
        );
        assert_eq!(
            fencing.cover_end(reply).err(),
            Some(regressed()),
            "{road}: applied"
        );
        let key = Key::Page(shard(), 0);
        assert!(
            matches!(
                trace.take()[..],
                [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
                    if [written, read] == [key; 2] && expect == known.version()
            ),
            "{road}: the store received the coverage write and then its re-read alone"
        );
        assert_eq!(fencing.known(0), Some(&known), "{road}");
        assert!(fencing.coverage().is_none(), "{road}: the answer latches");
        assert_eq!(
            [commits(&store, 0), commits(&store, 1)],
            before,
            "{road}: no page is written"
        );
        assert!(!lane.withdrawn(), "{road}: the answer is the fencing's");
    }
}

/// A re-read under the tenure's own fence and valid in form, below a version that an earlier re-read returned, is a
/// store regression, though no write of the tenure was acknowledged at that version. The tenure's fence write is
/// acknowledged, two commits of the same page raise the version by two, and the re-read behind the tenure's failed
/// write takes it. The store then goes back to the fence write, and a further write re-reads the page there on each
/// road. The two versions hold one page, so the version alone tells the re-read's page from the known one.
///
/// A second row on each road holds the bound one version below the known one, and the page that the answer names.
/// It runs the re-read over page 1 with one commit of the same page in place of two. The answer names page 1, the page
/// keeps its known value, no commit of it follows and the client that read is not withdrawn.
///
/// A third row on each road holds the version test to the reply's own page. Page 0 stays at its fence write, two
/// commits of page 1's own bytes raise page 1 by two, the re-read behind a failed write takes it there, and the store
/// goes back by one commit: page 1 then comes back one version below its known one and one above page 0's known
/// one, which the second row's page equals. A test against page 0's known version takes the third row's page. In the
/// second and third rows a client with no mark of the page carries the write and its re-read, the reply shows page
/// 1's regression to [`Fencing::shown`] and answers it when applied, and the fencing keeps page 1's known read whole.
#[test]
fn a_reread_below_a_version_an_earlier_reread_returned_withdraws_as_a_regression() {
    for (road, limit) in roads() {
        let store = seeded();
        let mut client = process(&store, &MemLog::default());
        let mut fencing = fenced(&mut client, &earlier());
        let earlier_store = store.0.borrow().clone();
        let same = page(&store, 0);
        plant(&store, &same);
        plant(&store, &same);
        let held = entry(0, 1, 2);
        assert_eq!(
            fencing.cover_page(&mut client, &[held]),
            Ok(Progress::Unresolved)
        );
        *store.0.borrow_mut() = earlier_store;
        store.0.borrow_mut().limit = limit;
        let known = fencing.known(0).unwrap();
        let next = stored_version(&store).next().unwrap();
        assert_eq!(Some(known.version()), next.next());
        assert_eq!((known.value(), &page(&store, 0)), (&same, &same));
        reread_withdraws(road, &record(), &store, fencing, &[held], regressed());

        for above in [1, 2] {
            let row = format!("{road}, page 1 raised by {above}");
            let store = seeded();
            let mut client = process(&store, &MemLog::default());
            let mut fencing = fenced(&mut client, &earlier());
            let key = Key::Page(shard(), 1);
            let fence_write = fencing.known(1).cloned().unwrap();
            let mut below = store.0.borrow().clone();
            let mut raised = fence_write.version();
            for _ in 0..above {
                below = store.0.borrow().clone();
                let same = Write::Exact {
                    expect: raised,
                    value: fence_write.value().encode(),
                };
                raised = raised.next().unwrap();
                assert_eq!(
                    store.clone().write(&key, &same),
                    Outcome::Committed(raised),
                    "{row}"
                );
            }
            assert_eq!(
                fencing.cover_page(&mut client, &[entry(1, 1, 2)]),
                Ok(Progress::Unresolved),
                "{row}"
            );
            *store.0.borrow_mut() = below;
            store.0.borrow_mut().limit = limit;
            let known = fencing.known(1).cloned().unwrap();
            let stored = store.0.borrow().current(&key).unwrap().version;
            assert_eq!(
                (known.version(), stored.next()),
                (raised, Some(raised)),
                "{row}: the store holds page 1 one version below the known one"
            );
            assert_eq!(
                (known.value(), &page(&store, 1)),
                (fence_write.value(), fence_write.value()),
                "{row}: the two versions hold one page"
            );
            let zero = fencing.known(0).unwrap().version();
            assert_eq!(
                (zero, stored > zero),
                (fence_write.version(), above == 2),
                "{row}: page 0 is known at its fence write, and the third row's page 1 comes back above that version"
            );
            let before = commits(&store, 1);
            let trace = Recorder::new(&store);
            let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
            let regression = Withdraw::Store(StoreError::Regression(Regression::Value(key)));
            let covered = entry(1, 5, 9);
            let reply = refused_then_reread(&row, &mut fencing, &mut lane, covered, || {});
            assert!(
                matches!(&reply.answer, Answer::Reread { read: Ok(read), .. }
                    if (read.version(), read.value()) == (stored, fence_write.value())),
                "{row}: the re-read returns page 1's bytes one version below the known one: {:?}",
                reply.answer
            );
            assert_eq!(
                fencing.shown(&reply),
                Some(regression),
                "{row}: as evidence"
            );
            assert_eq!(
                fencing.cover_end(reply).err(),
                Some(regression),
                "{row}: applied"
            );
            assert!(
                matches!(
                    trace.take()[..],
                    [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
                        if [written, read] == [key; 2] && expect == known.version()
                ),
                "{row}: the store received page 1's write on the known version and then its re-read alone"
            );
            assert_eq!(fencing.known(1), Some(&known), "{row}");
            assert_eq!(
                commits(&store, 1),
                before,
                "{row}: no commit of page 1 follows"
            );
            assert!(!lane.withdrawn(), "{row}: the answer is the fencing's");
        }
    }
}

/// A page that a re-read behind a size rejection returned is the page's known value while the saturated write that
/// follows it is unresolved, so a later re-read is held to that version and not to the last acknowledged one. The
/// store takes, behind the tenure's fence write, a page under the own fence with one entry, and rejects the tenure's
/// coverage write for its size. The re-read, applied by itself, answers the saturated write as the next request and
/// no rebase, and the known read is then the returned one whole: the planted page at its version. The request that
/// follows is one exact write of the saturated page on that version. It times out with no commit, its step is
/// unresolved, and the planted read remains the basis over a store that holds the planted page.
#[test]
fn a_reread_behind_a_size_rejection_is_the_known_value_ahead_of_the_saturated_write() {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    let fence_write = fencing.known(0).unwrap().version();
    let planted = with_an_entry(earlier().get());
    plant(&store, &planted);
    store.0.borrow_mut().limit = page_len(0);
    let trace = Recorder::new(&store);
    let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
    let reply = refused_then_reread("", &mut fencing, &mut lane, entry(0, 1, 2), || {});
    let Answer::Reread {
        saturate: true,
        read: Ok(returned),
    } = &reply.answer
    else {
        panic!(
            "the re-read ahead of the saturated write returns a page: {:?}",
            reply.answer
        );
    };
    let returned = returned.clone();
    assert_eq!(
        (Some(returned.version()), returned.value()),
        (fence_write.next(), &planted),
        "the re-read returns the planted page one version above the fence write"
    );
    assert_eq!(fencing.shown(&reply), None);
    let Ok(Cover::Next(saturating)) = fencing.cover_end(reply) else {
        panic!("the re-read's step answers the saturated write as the next request, and no rebase");
    };
    assert_eq!(
        fencing.known(0),
        Some(&returned),
        "the returned read is the known value ahead of the saturated write"
    );
    let key = Key::Page(shard(), 0);
    assert!(
        matches!(
            trace.take()[..],
            [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
                if [written, read] == [key; 2] && expect == fence_write
        ),
        "the store received the rejected write on the fence write's version and then its re-read"
    );
    let committed = commits(&store, 0);
    store.schedule(Arm::Timeout { commit: false });
    let timed_out = saturating.run(&mut lane);
    let saturated = CoveragePage {
        saturated: true,
        entries: Vec::new(),
        ..planted.clone()
    };
    assert!(
        matches!(
            &trace.take()[..],
            [Request::Write(written, Write::Exact { expect, value })]
                if *written == key && *expect == returned.version() && *value == saturated.encode()
        ),
        "one exact write of the saturated page follows, on the version of the returned read"
    );
    let applied = fencing.cover_end(timed_out);
    assert!(matches!(applied, Ok(Cover::Unresolved)), "{applied:?}");
    assert_eq!(
        fencing.known(0),
        Some(&returned),
        "the returned read remains the basis behind the timed-out write"
    );
    assert_eq!(
        (commits(&store, 0), page(&store, 0)),
        (committed, planted),
        "the saturated write did not commit"
    );
    assert_eq!(fencing.known(0).unwrap().version(), stored_version(&store));
}

/// A re-read below the version the tenure knows takes the form check ahead of the version test, on each road. A page
/// under the tenure's own fence that reads saturated and holds an entry refuses as malformed, and a page under a later
/// tenure's fence, valid in every other respect, answers the newer fence. A page that passes the form check answers
/// the regression. The store goes back to what it held ahead of the tenure's fence, and the page commits over that.
#[test]
fn a_reread_below_the_known_version_answers_the_form_check_first() {
    let (own, fence) = (earlier().get(), later().get());
    let malformed = Withdraw::Malformed { page: 0 };
    let newer = Withdraw::NewerFence { page: 0, fence };
    for (row, planted, answer) in [
        ("malformed", saturated_with_an_entry(own), malformed),
        ("newer fence", with_an_entry(fence), newer),
        ("valid", with_an_entry(own), regressed()),
    ] {
        for (road, limit) in roads() {
            let store = seeded();
            let earlier_store = store.0.borrow().clone();
            let (fencing, lost) = fenced_over_a_lost_write(&store);
            *store.0.borrow_mut() = earlier_store;
            plant(&store, &planted);
            store.0.borrow_mut().limit = limit;
            assert!(stored_version(&store) < fencing.known(0).unwrap().version());
            let row = format!("{row}, {road}");
            reread_withdraws(&row, &record(), &store, fencing, &[lost], answer);
        }
    }
}

/// A re-read at exactly the version the tenure knows answers the newer fence and the form check ahead of the compare
/// with the known page. The store lost the tenure's acknowledged write and then took, at that write's version, a page
/// under the tenure's own fence that reads saturated and holds an entry (row one), or a page under a later tenure's
/// fence that is valid in every other respect (row two). Each differs from the known page at its version, and the
/// tenure refuses the first as malformed and answers the second with the newer fence: a compare with the known page
/// that stood ahead of the fence and the form would answer a store regression for both. Row three holds the fence
/// ahead of the form: the page of row one under the later tenure's fence answers the newer fence, and a form check
/// that stood first would name it malformed, or show nothing of the later tenure. The road is the one behind a
/// size rejection, since a write on the version the store holds passes its condition, and a client with no mark of
/// the page carries it. As evidence the first page shows nothing, its refusal being the step's, and the other two
/// show the newer fence.
#[test]
fn a_reread_at_the_known_version_answers_the_newer_fence_and_the_form_check_first() {
    let (own, fence) = (earlier().get(), later().get());
    let malformed = Withdraw::Malformed { page: 0 };
    let newer = Withdraw::NewerFence { page: 0, fence };
    for (row, planted, answer, shown) in [
        ("malformed", saturated_with_an_entry(own), malformed, None),
        ("newer fence", with_an_entry(fence), newer, Some(newer)),
        (
            "malformed under a newer fence",
            saturated_with_an_entry(fence),
            newer,
            Some(newer),
        ),
    ] {
        let store = seeded();
        let (fencing, lost) = fenced_over_a_lost_write(&store);
        plant(&store, &planted);
        let known = fencing.known(0).unwrap();
        assert_eq!(
            (known.version(), known.value() == &planted),
            (stored_version(&store), false),
            "{row}: premise, the planted page stands at the known version and differs from the known page"
        );
        store.0.borrow_mut().limit = page_len(0);
        let mut evidence = fencing.clone();
        let mut lane = process(&store, &MemLog::default());
        let reply = refused_then_reread(row, &mut evidence, &mut lane, entry(0, 5, 9), || {});
        assert_eq!(evidence.shown(&reply), shown, "{row}: as evidence");
        reread_withdraws(row, &record(), &store, fencing, &[lost], answer);
    }
}

/// A re-read under the tenure's own fence that reads saturated and holds no entry is a store regression below the
/// version the tenure knows, on each road. The form check accepts the page, and it keeps the successor rule over the
/// known page, since it keeps the fence and blocks every pair there; the version alone refuses it. The held coverage
/// takes no saturation from the refused page. The store goes back to what it held ahead of the tenure's fence, and the
/// page commits over that.
#[test]
fn a_reread_of_a_saturated_page_below_the_known_version_withdraws_as_a_regression() {
    let planted = CoveragePage {
        fence: earlier().get(),
        saturated: true,
        entries: Vec::new(),
        ..CoveragePage::default()
    };
    for (road, limit) in roads() {
        let store = seeded();
        let earlier_store = store.0.borrow().clone();
        let (fencing, lost) = fenced_over_a_lost_write(&store);
        *store.0.borrow_mut() = earlier_store;
        plant(&store, &planted);
        store.0.borrow_mut().limit = limit;
        let known = fencing.known(0).unwrap();
        assert!(stored_version(&store) < known.version(), "{road}");
        assert_eq!(
            planted.succeeds(known.value()),
            Ok(()),
            "{road}: premise, the planted page keeps the successor rule over the known page"
        );
        reread_withdraws(road, &record(), &store, fencing, &[lost], regressed());
    }
}

/// A re-read under the tenure's own fence that reads saturated and holds no entry is a store regression below the
/// version the tenure knows where the known page reads saturated too. The tenure commits page 0 saturated behind a
/// size rejection and repeats the write, and the store acknowledges the repeat one version above the stored page and
/// loses it: one saturated page at two versions. The next write fails its condition and re-reads the older page
/// through a client with no mark of it. The version alone refuses the page: the reply shows the regression to
/// [`Fencing::shown`] and its step answers it, with no rebase, the fencing keeps its known read, and a further cover
/// is answered from the latch with no request.
#[test]
fn a_reread_of_a_saturated_page_below_the_known_version_of_a_saturated_page_withdraws_as_a_regression()
 {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let mut fencing = fenced(&mut client, &earlier());
    store.0.borrow_mut().limit = page_len(0);
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(0, 1, 2)]),
        Ok(Progress::Done)
    );
    store.0.borrow_mut().limit = ITEM_LIMIT;
    let committed = fencing.known(0).cloned().unwrap();
    assert!(committed.value().saturated && committed.value().entries.is_empty());
    store.schedule(Arm::LostWrite);
    assert_eq!(
        fencing.cover_page(&mut client, &[entry(0, 5, 9)]),
        Ok(Progress::Done),
        "the repeat of the saturated page"
    );
    let known = fencing.known(0).cloned().unwrap();
    assert_eq!(
        (Some(known.version()), known.value(), stored_version(&store)),
        (
            committed.version().next(),
            committed.value(),
            committed.version()
        ),
        "premise: the repeat is acknowledged one version above the stored page with the same saturated value"
    );
    assert_eq!(&page(&store, 0), committed.value());
    let before = [commits(&store, 0), commits(&store, 1)];
    let trace = Recorder::new(&store);
    let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
    let reply = refused_then_reread("", &mut fencing, &mut lane, entry(0, 7, 8), || {});
    assert!(
        matches!(&reply.answer, Answer::Reread { saturate: false, read: Ok(read) } if *read == committed),
        "the failed condition re-reads the committed read, one version below the known one: {:?}",
        reply.answer
    );
    assert_eq!(fencing.shown(&reply), Some(regressed()), "as evidence");
    let applied = fencing.cover_end(reply);
    assert!(
        matches!(applied, Err(answer) if answer == regressed()),
        "applied: a regression of the page and no rebase: {applied:?}"
    );
    assert_eq!(fencing.known(0), Some(&known));
    assert!(fencing.coverage().is_none(), "the regression latches");
    assert_eq!(
        fencing.cover_page(&mut lane, &[entry(1, 5, 9)]),
        Err(regressed()),
        "a further cover, for page 1, is answered from the latch"
    );
    let key = Key::Page(shard(), 0);
    assert!(
        matches!(
            trace.take()[..],
            [Request::Write(written, Write::Exact { expect, .. }), Request::Read(read)]
                if [written, read] == [key; 2] && expect == known.version()
        ),
        "the store received the coverage write and then its re-read alone"
    );
    assert_eq!(
        [commits(&store, 0), commits(&store, 1)],
        before,
        "no page is written"
    );
    assert!(!lane.withdrawn(), "the answer is the fencing's");
}

fn stored_by_earlier(entries: &[Entry]) -> Shared {
    let store = seeded();
    let mut client = process(&store, &MemLog::default());
    let writer = fenced(&mut client, &earlier());
    let planted = CoveragePage {
        fence: earlier().get(),
        saturated: false,
        entries: super::encode_entries(entries),
        ..CoveragePage::default()
    };
    client.replace(writer.known(0).unwrap(), planted).unwrap();
    store
}

fn covered_low(fencing: &Fencing) -> Vec<u64> {
    let covers = |version: &u64| (fencing.partial()).covers(&key_on(0), CacheVersion(*version));
    (0..=7).filter(covers).collect()
}

/// The fixture stores adjacent versions 1 and 2 separately, and version 4 behind a gap. A later tenure covers
/// version 5 and the next covers version 3: each page value holds the union of the new interval with the entries
/// it touches, and version 3 stays admitted until it is covered.
#[test]
fn a_tenure_over_a_page_of_separate_touching_intervals_joins_them_and_keeps_the_gap_between_two() {
    let store = stored_by_earlier(&[entry(0, 1, 1), entry(0, 2, 2), entry(0, 4, 4)]);
    let entries = |store: &Shared| decode_entries(&page(store, 0).entries).unwrap();
    let mut client = process(&store, &MemLog::default());
    let mut second = fenced(&mut client, &later());
    assert_eq!(covered_low(&second), [1, 2, 4], "behind the second fence");
    let fifth = second.cover_page(&mut client, &[entry(0, 5, 5)]);
    assert_eq!(fifth, Ok(Progress::Done));
    assert_eq!(
        entries(&store),
        [entry(0, 1, 1), entry(0, 2, 2), entry(0, 4, 5)],
        "version 5 joins the entry it touches, and the entries it does not touch stay"
    );
    assert_eq!(covered_low(&second), [1, 2, 4, 5]);
    let mut successor = process(&store, &MemLog::default());
    let mut third = fenced(&mut successor, &next());
    assert_eq!(covered_low(&third), [1, 2, 4, 5], "behind the third fence");
    let gap = third.cover_page(&mut successor, &[entry(0, 3, 3)]);
    assert_eq!(gap, Ok(Progress::Done));
    assert_eq!(entries(&store), [entry(0, 1, 5)]);
    assert_eq!(covered_low(&third), [1, 2, 3, 4, 5]);
}

/// Covering either endpoint when the page stores the other produces [u64::MAX - 1, u64::MAX].
#[test]
fn an_interval_that_touches_another_at_the_top_version_joins_it_and_keeps_that_version() {
    let top = u64::MAX;
    for (row, stored, asked) in [
        ("the top version is asked", top - 1, top),
        ("the top version is stored", top, top - 1),
    ] {
        let store = stored_by_earlier(&[entry(0, stored, stored)]);
        let mut client = process(&store, &MemLog::default());
        let mut second = fenced(&mut client, &later());
        let written = second.cover_page(&mut client, &[entry(0, asked, asked)]);
        assert_eq!(written, Ok(Progress::Done), "{row}");
        let held = decode_entries(&page(&store, 0).entries).unwrap();
        assert_eq!(held, [entry(0, top - 1, top)], "{row}");
        let third = fenced(&mut process(&store, &MemLog::default()), &next());
        for (tenure, fencing) in [("second", &second), ("third", &third)] {
            let covers = |version| (fencing.partial()).covers(&key_on(0), CacheVersion(version));
            assert!(covers(top) && covers(top - 1), "{row}: the {tenure} tenure");
            assert!(!covers(top - 2), "{row}: the {tenure} tenure");
        }
    }
}

/// The draft counts the three stored entries separately, so adding a new key saturates coverage before the write
/// runs.
#[test]
fn a_new_key_on_a_full_page_of_separate_touching_intervals_saturates_ahead_of_its_write() {
    let capped = ShardRecord {
        page_cap: NonZeroU32::new(page_len(3) as u32).unwrap(),
        ..record()
    };
    let store = stored_by_earlier(&[entry(0, 1, 1), entry(0, 2, 2), entry(0, 3, 3)]);
    let (mut asked, mut bystander) = (entry(0, 7, 7), entry(0, 9, 9));
    asked.0[31] ^= 1;
    bystander.0[30] ^= 1;
    let mut client = process(&store, &MemLog::default());
    let mut fencing = Fencing::new(&capped, &later(), INTERVALS).unwrap();
    for at in 0..2 {
        assert_eq!(fencing.fence(&mut client, at), Ok(Progress::Done));
    }
    let mut held_alone = fencing.clone();
    held_alone.hold(asked);
    assert!(
        !covers(&held_alone, bystander),
        "premise: the held entry alone leaves another key of the page admitted"
    );
    let request = fencing.cover_begin(&[asked]).unwrap().unwrap();
    assert!(
        covers(&fencing, bystander) && !page(&store, 0).saturated,
        "the coverage is saturated before the request runs"
    );
    assert!(matches!(
        fencing.cover_end(request.run(&mut client)),
        Ok(Cover::Done)
    ));
    let stored = page(&store, 0);
    assert!(stored.saturated && stored.entries.is_empty());
}
