//! ROOM: a tenure holds at most its room of entries over its shard's pages together. The write that would add an
//! entry past the room is committed saturated, a saturation returns its page's entries to the room, and a write
//! that adds no entry keeps its page.

use super::super::super::store::Client;
use super::super::super::store::sim::{MemLog, Shared};
use super::super::super::store_tests::{client, page, record, seeded};
use super::saturated_tests::{cover, entry, key, refuses_every_version};
use super::{ENTRY_LEN, Fencing, Interval, Progress, decode_entries};
use crate::storage::{CacheVersion, Session, session_at};

/// A fencing of the record's two pages of 4,096 bytes, which hold 84 entries each, held to `room` entries.
fn fenced(client: &mut Client<Shared, MemLog>, session: &Session, room: usize) -> Fencing {
    let mut fencing = Fencing::new(&record(), session, 4).unwrap().held_to(room);
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done), "page {at}");
    }
    fencing
}

/// A tenure with a room of three entries that holds three: two keys of page 0 and one of page 1.
fn at_room(store: &Shared) -> (Client<Shared, MemLog>, Fencing) {
    let mut client = client(store);
    let mut fencing = fenced(&mut client, &session_at(3, 0), 3);
    for held in [entry(0, 1), entry(0, 2), entry(1, 1)] {
        cover(&mut fencing, &mut client, held);
    }
    let stored = [page(store, 0), page(store, 1)];
    assert_eq!(stored[0].entries.len(), 2 * ENTRY_LEN);
    assert_eq!(stored[1].entries.len(), ENTRY_LEN);
    assert!(!stored[0].saturated && !stored[1].saturated);
    (client, fencing)
}

#[test]
fn the_write_of_a_new_key_at_the_room_is_committed_saturated_and_the_other_page_keeps_its_entries()
{
    let store = seeded();
    let (mut client, mut fencing) = at_room(&store);
    cover(&mut fencing, &mut client, entry(1, 2));
    let stored = page(&store, 1);
    assert!(
        stored.saturated && stored.entries.is_empty(),
        "the fourth entry falls on page 1, which holds one of 84: {stored:?}"
    );
    assert!(fencing.known_saturated(&key(1, 9)));
    assert!(refuses_every_version(&fencing, &key(1, 9)));
    let other = page(&store, 0);
    assert!(!other.saturated, "page 0 took no entry: {other:?}");
    assert_eq!(other.entries.len(), 2 * ENTRY_LEN);
    assert!(!fencing.known_saturated(&key(0, 1)));
    assert!(!fencing.admits(&key(0, 1), CacheVersion(7)));
    assert!(fencing.admits(&key(0, 1), CacheVersion(10)));
}

#[test]
fn a_saturation_returns_its_page_s_entries_to_the_room() {
    let store = seeded();
    let (mut client, mut fencing) = at_room(&store);
    cover(&mut fencing, &mut client, entry(1, 2));
    // Page 1 is saturated and holds none, so the shard holds two of three.
    cover(&mut fencing, &mut client, entry(0, 3));
    let stored = page(&store, 0);
    assert!(!stored.saturated, "the third entry of the room: {stored:?}");
    assert_eq!(stored.entries.len(), 3 * ENTRY_LEN);
    assert!(fencing.admits(&key(0, 4), CacheVersion(7)));
    cover(&mut fencing, &mut client, entry(0, 4));
    let stored = page(&store, 0);
    assert!(stored.saturated && stored.entries.is_empty(), "{stored:?}");
    assert_eq!(fencing.census().map(|census| census.saturated), Some(2));
}

#[test]
fn a_write_that_adds_no_entry_at_the_room_keeps_its_page() {
    let store = seeded();
    let (mut client, mut fencing) = at_room(&store);
    // 10..=12 touches the 5..=9 that page 1 holds for the key, so the two are one interval and one entry.
    let touching = Interval::new(CacheVersion(10), CacheVersion(12)).unwrap();
    cover(&mut fencing, &mut client, (key(1, 1), touching));
    let joined = Interval::new(CacheVersion(5), CacheVersion(12)).unwrap();
    let stored = page(&store, 1);
    assert!(!stored.saturated, "{stored:?}");
    assert_eq!(
        decode_entries(&stored.entries),
        Some(vec![(key(1, 1), joined)])
    );
    // An interval that the page already holds changes nothing.
    cover(&mut fencing, &mut client, entry(0, 2));
    let stored = page(&store, 0);
    assert!(!stored.saturated, "{stored:?}");
    assert_eq!(stored.entries.len(), 2 * ENTRY_LEN);
    assert!(fencing.admits(&key(1, 1), CacheVersion(13)));
    assert!(!fencing.admits(&key(1, 1), CacheVersion(11)));
}

#[test]
fn an_invalidate_of_a_new_key_at_the_room_spares_no_version() {
    let store = seeded();
    let mut client = client(&store);
    let mut fencing = fenced(&mut client, &session_at(3, 0), 3);
    cover(&mut fencing, &mut client, entry(0, 1));
    cover(&mut fencing, &mut client, entry(0, 2));
    // Version 10 lies above the entry's 5..=9, and the entry is the room's third.
    assert!(fencing.spares(entry(1, 2), CacheVersion(10)));
    cover(&mut fencing, &mut client, entry(1, 1));
    assert!(
        !fencing.spares(entry(1, 2), CacheVersion(10)),
        "the entry would be the room's fourth, so its page saturates"
    );
    let touching = Interval::new(CacheVersion(10), CacheVersion(12)).unwrap();
    assert!(
        fencing.spares((key(1, 1), touching), CacheVersion(13)),
        "the interval joins the key's entry and adds none"
    );
}

#[test]
fn an_entry_held_past_the_room_saturates_its_page_in_the_coverage_ahead_of_any_write() {
    let store = seeded();
    let (_, mut fencing) = at_room(&store);
    assert!(fencing.admits(&key(1, 9), CacheVersion(7)));
    fencing.hold(entry(1, 2));
    assert!(refuses_every_version(&fencing, &key(1, 9)));
    assert!(!fencing.known_saturated(&key(1, 9)));
    assert_eq!(fencing.growth().held_saturated_pages, 1);
    assert!(fencing.admits(&key(0, 9), CacheVersion(7)));
    let stored = page(&store, 1);
    assert!(!stored.saturated, "no write was issued: {stored:?}");
    assert_eq!(stored.entries.len(), ENTRY_LEN);
}

#[test]
fn a_later_tenure_counts_the_entries_it_read_toward_its_room() {
    let store = seeded();
    drop(at_room(&store));
    let mut client = client(&store);
    let mut later = fenced(&mut client, &session_at(3, 1), 3);
    assert_eq!(later.census().map(|census| census.saturated), Some(0));
    assert!(later.admits(&key(1, 9), CacheVersion(7)));
    cover(&mut later, &mut client, entry(1, 2));
    let stored = page(&store, 1);
    assert!(
        stored.saturated && stored.entries.is_empty(),
        "the later tenure read three entries and its room is three: {stored:?}"
    );
    assert!(!page(&store, 0).saturated);
}

#[test]
fn a_tenure_that_read_more_than_its_room_keeps_a_page_whose_write_adds_no_entry() {
    let store = seeded();
    drop(at_room(&store));
    let mut client = client(&store);
    // The pages hold three entries, two of them on page 0, and this tenure's room is two.
    let mut later = fenced(&mut client, &session_at(3, 1), 2);
    let touching = Interval::new(CacheVersion(10), CacheVersion(12)).unwrap();
    cover(&mut later, &mut client, (key(0, 1), touching));
    let stored = page(&store, 0);
    assert!(!stored.saturated, "the write joins an entry: {stored:?}");
    assert_eq!(stored.entries.len(), 2 * ENTRY_LEN);
    cover(&mut later, &mut client, entry(0, 3));
    let stored = page(&store, 0);
    assert!(stored.saturated && stored.entries.is_empty(), "{stored:?}");
}
