//! `Fencing::known_saturated` returns `true` when the fencing serves and knows the key's page is saturated, and
//! `Fencing::admits` then refuses every version of that key.

use std::num::NonZeroU32;

use super::super::super::store::Client;
use super::super::super::store::sim::{Arm, MemLog, Shared};
use super::super::super::store_tests::{client, page, record, seeded};
use super::{Entry, Fencing, Interval, Progress, Withdraw, page_len, page_of};
use crate::failover::records::ShardRecord;
use crate::storage::{CacheVersion, Session, session_at};

const VERSIONS: [u64; 4] = [0, 5, 7, u64::MAX];

pub(super) fn key(page: u16, n: u8) -> [u8; 32] {
    let pages = record().pages;
    let mut key = [n; 32];
    let head = u64::from(page) + u64::from(pages.get()) * u64::from(n);
    key[..8].copy_from_slice(&head.to_le_bytes());
    assert_eq!(page_of(&key, pages), page);
    key
}

pub(super) fn entry(page: u16, n: u8) -> Entry {
    let interval = Interval::new(CacheVersion(5), CacheVersion(9)).unwrap();
    (key(page, n), interval)
}

fn unfenced(session: &Session) -> Fencing {
    let two_entries = ShardRecord {
        page_cap: NonZeroU32::new(page_len(2) as u32).unwrap(),
        ..record()
    };
    Fencing::new(&two_entries, session, 4).unwrap()
}

fn fenced(client: &mut Client<Shared, MemLog>, session: &Session) -> Fencing {
    let mut fencing = unfenced(session);
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done), "page {at}");
    }
    fencing
}

pub(super) fn cover(fencing: &mut Fencing, client: &mut Client<Shared, MemLog>, entry: Entry) {
    assert_eq!(fencing.cover_page(client, &[entry]), Ok(Progress::Done));
}

pub(super) fn refuses_every_version(fencing: &Fencing, key: &[u8; 32]) -> bool {
    VERSIONS
        .iter()
        .all(|&version| !fencing.admits(key, CacheVersion(version)))
}

fn saturating(store: &Shared) -> (Client<Shared, MemLog>, Fencing) {
    let mut client = client(store);
    let mut fencing = fenced(&mut client, &session_at(3, 0));
    for n in 1..=3 {
        cover(&mut fencing, &mut client, entry(1, n));
    }
    let stored = page(store, 1);
    assert!(
        stored.saturated && stored.entries.is_empty(),
        "the third entry of page 1 saturates it: {stored:?}"
    );
    (client, fencing)
}

#[test]
fn a_page_the_tenure_s_write_saturated_reads_saturated_for_each_of_its_keys() {
    let store = seeded();
    let (_, fencing) = saturating(&store);
    for n in 1..=4 {
        assert!(fencing.known_saturated(&key(1, n)), "key {n} of page 1");
        assert!(refuses_every_version(&fencing, &key(1, n)), "key {n}");
    }
    assert!(!fencing.known_saturated(&key(0, 1)), "a key of page 0");
    assert!(fencing.admits(&key(0, 1), CacheVersion(7)));
}

#[test]
fn an_interval_and_a_held_entry_exclude_their_versions_and_read_unsaturated() {
    let store = seeded();
    let (mut client, mut fencing) = saturating(&store);
    cover(&mut fencing, &mut client, entry(0, 1));
    fencing.hold(entry(0, 2));
    for n in 1..=2 {
        let key = key(0, n);
        assert!(!fencing.admits(&key, CacheVersion(7)), "key {n}");
        assert!(!fencing.admits(&key, CacheVersion(0)), "key {n}");
        assert!(fencing.admits(&key, CacheVersion(10)), "key {n}");
        assert!(!fencing.known_saturated(&key), "key {n}");
    }
}

#[test]
fn a_later_tenure_reads_saturated_for_a_stored_saturated_page_that_holds_no_entry() {
    let store = seeded();
    drop(saturating(&store));
    let later = fenced(&mut client(&store), &session_at(3, 1));
    assert!(later.known_saturated(&key(1, 9)));
    assert!(refuses_every_version(&later, &key(1, 9)));
    assert!(!later.known_saturated(&key(0, 9)));
}

#[test]
fn a_saturation_whose_write_has_no_known_outcome_reads_unsaturated_until_the_page_is_known_saturated()
 {
    for commit in [false, true] {
        let store = seeded();
        let mut client = client(&store);
        let mut fencing = fenced(&mut client, &session_at(3, 0));
        for n in 1..=2 {
            cover(&mut fencing, &mut client, entry(1, n));
        }
        store.schedule(Arm::Timeout { commit });
        assert_eq!(
            fencing.cover_page(&mut client, &[entry(1, 3)]),
            Ok(Progress::Unresolved),
            "commit {commit}"
        );
        assert_eq!(page(&store, 1).saturated, commit);
        assert!(
            refuses_every_version(&fencing, &key(1, 4)),
            "commit {commit}: the saturation is held ahead of its write"
        );
        assert!(!fencing.known_saturated(&key(1, 4)), "commit {commit}");
        assert_eq!(
            fencing.census().map(|census| census.saturated),
            Some(0),
            "commit {commit}"
        );
        let done = (0..3).any(|_| {
            let step = fencing.cover_page(&mut client, &[entry(1, 3)]);
            step == Ok(Progress::Done)
        });
        assert!(done, "commit {commit}: the retry is acknowledged");
        assert!(fencing.known_saturated(&key(1, 4)), "commit {commit}");
        assert_eq!(
            fencing.census().map(|census| census.saturated),
            Some(1),
            "commit {commit}"
        );
    }
}

#[test]
fn a_fencing_with_an_unfenced_page_or_a_withdrawal_reads_unsaturated() {
    let store = seeded();
    let (mut client, mut earlier) = saturating(&store);
    let mut partial = unfenced(&session_at(3, 1));
    assert_eq!(partial.fence(&mut client, 1), Ok(Progress::Done));
    assert!(
        !partial.known_saturated(&key(1, 1)) && !partial.admits(&key(1, 1), CacheVersion(7)),
        "page 0 is unfenced"
    );
    assert!(earlier.known_saturated(&key(1, 1)));
    let withdrawn = earlier.cover_page(&mut client, &[entry(1, 4)]);
    assert!(
        matches!(withdrawn, Err(Withdraw::NewerFence { page: 1, .. })),
        "{withdrawn:?}"
    );
    assert!(
        !earlier.known_saturated(&key(1, 1)) && !earlier.admits(&key(1, 1), CacheVersion(7)),
        "a later tenure fenced page 1"
    );
}
