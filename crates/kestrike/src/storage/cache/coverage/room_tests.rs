//! ROOM: a coverage holds at most its room's entries over its pages. The add that takes it past the room saturates
//! its own page alone, and the room takes that page's entries back; `Fencing::cover_begin` writes that page
//! saturated, again where the first write's outcome is unknown; and the room that `Fencing::new` gives a record's
//! coverage, the entries of its pages at `C_page`, saturates no page ahead of the page's own bound.

use std::num::{NonZeroU16, NonZeroU32};
use std::sync::Arc;

use super::super::super::store::Client;
use super::super::super::store::sim::{Arm, MemLog, Shared};
use super::super::super::store_tests::{client, page, record, seeded};
use super::{Coverage, ENTRY_LEN, Entry, Fencing, Interval, Limits, Progress, page_len, page_of};
use crate::failover::records::ShardRecord;
use crate::storage::{CacheVersion, Session, session_at};

/// The pages of the in-memory cases.
const FOUR: NonZeroU16 = NonZeroU16::new(4).unwrap();

const VERSIONS: [u64; 4] = [0, 5, 7, u64::MAX];

/// Key `n` of page `page` among `pages`.
fn key(pages: NonZeroU16, page: u16, n: u8) -> [u8; 32] {
    let mut key = [n; 32];
    let head = u64::from(page) + u64::from(pages.get()) * u64::from(n);
    key[..8].copy_from_slice(&head.to_le_bytes());
    assert_eq!(page_of(&key, pages), page);
    key
}

fn entry(pages: NonZeroU16, page: u16, n: u8) -> Entry {
    let interval = Interval::new(CacheVersion(5), CacheVersion(9)).unwrap();
    (key(pages, page, n), interval)
}

/// A coverage of four pages of up to eight entries each, under a room of `room` entries.
fn roomed(room: usize) -> Coverage {
    let limits = Limits {
        intervals: 4,
        page_bytes: page_len(8),
    };
    Coverage {
        room,
        ..Coverage::new(FOUR, limits)
    }
}

fn sorted(mut entries: Vec<Entry>) -> Vec<Entry> {
    entries.sort_unstable();
    entries
}

#[test]
fn the_add_past_the_room_saturates_its_own_page_and_the_room_takes_its_entries_back() {
    let mut coverage = roomed(3);
    let first = [entry(FOUR, 0, 1), entry(FOUR, 1, 1), entry(FOUR, 1, 2)];
    for entry in first {
        coverage.insert(entry);
    }
    assert_eq!(
        coverage.saturated, [false; 4],
        "three entries fill the room"
    );
    // A fourth entry passes the room. Its page, 2, saturates, and not page 1, which holds the most.
    coverage.insert(entry(FOUR, 2, 1));
    assert_eq!(coverage.saturated, [false, false, true, false]);
    for version in VERSIONS {
        assert!(coverage.covers(&key(FOUR, 2, 7), CacheVersion(version)));
    }
    assert_eq!(coverage.entries(), sorted(first.to_vec()));
    // Page 0 holds one entry. Its second passes the room again, and the room takes both back.
    coverage.insert(entry(FOUR, 0, 2));
    assert_eq!(coverage.saturated, [true, false, true, false]);
    assert_eq!(coverage.entries(), sorted(first[1..].to_vec()));
    // Two entries stand in a room of three, so page 3 takes one and stays.
    coverage.insert(entry(FOUR, 3, 1));
    assert_eq!(coverage.saturated, [true, false, true, false]);
    let held = [first[1], first[2], entry(FOUR, 3, 1)];
    assert_eq!(coverage.entries(), sorted(held.to_vec()));
}

#[test]
fn admits_with_refuses_an_add_that_passes_the_room_and_admits_one_that_takes_no_entry() {
    let filled = |room| {
        let mut coverage = roomed(room);
        coverage.insert(entry(FOUR, 0, 1));
        coverage.insert(entry(FOUR, 1, 1));
        coverage
    };
    let behind = CacheVersion(13);
    assert!(
        !filled(2).admits_with(entry(FOUR, 2, 1), behind),
        "a third entry passes a room of two and saturates its page"
    );
    assert!(filled(3).admits_with(entry(FOUR, 2, 1), behind));
    // An interval that touches the held one of its key joins it: the add takes no entry of the room.
    let touching = Interval::new(CacheVersion(10), CacheVersion(12)).unwrap();
    assert!(filled(2).admits_with((key(FOUR, 0, 1), touching), behind));
}

#[test]
fn the_room_of_a_record_s_own_pages_saturates_no_page_ahead_of_the_page_s_bound() {
    let limits = Limits {
        intervals: 2,
        page_bytes: page_len(3),
    };
    // Four pages of three entries: the room `Fencing::new` gives such a record's coverage, beside a coverage with
    // no room, which saturates by its pages' bounds alone.
    let mut bounded = Coverage {
        room: 4 * 3,
        ..Coverage::new(FOUR, limits)
    };
    let mut unbounded = Coverage::new(FOUR, limits);
    let mut word = 0x9E37_79B9_7F4A_7C15_u64;
    for step in 0..600 {
        word = word
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let (page, n) = ((word >> 33) as u16 % 4, (word >> 40) as u8 % 6);
        let low = (word >> 48) % 32;
        let interval = Interval::new(CacheVersion(low), CacheVersion(low + (word >> 56) % 3));
        let entry = (key(FOUR, page, n), interval.unwrap());
        bounded.insert(entry);
        unbounded.insert(entry);
        assert_eq!(bounded.saturated, unbounded.saturated, "step {step}");
        assert_eq!(bounded.entries(), unbounded.entries(), "step {step}");
    }
    assert!(
        unbounded.saturated.contains(&true),
        "the stream fills a page past its bound"
    );
}

#[test]
fn a_fencing_gives_its_coverage_the_entries_of_the_record_s_pages_as_its_room() {
    // Two pages whose bound holds two entries and 47 bytes of a third: a room of four entries.
    let two_entries = ShardRecord {
        page_cap: NonZeroU32::new(page_len(2) as u32 + 47).unwrap(),
        ..record()
    };
    assert_eq!(two_entries.pages.get(), 2);
    let fencing = Fencing::new(&two_entries, &session_at(3, 0), 4).unwrap();
    assert_eq!(fencing.coverage.room, 4);
}

/// A fencing of the fixture's record, two pages of 4,096 bytes, with every page fenced, whose coverage holds a
/// room of two entries in place of the record's own.
fn fenced(client: &mut Client<Shared, MemLog>, session: &Session) -> Fencing {
    let mut fencing = Fencing::new(&record(), session, 4).unwrap();
    Arc::make_mut(&mut fencing.coverage).room = 2;
    for at in 0..record().pages.get() {
        assert_eq!(fencing.fence(client, at), Ok(Progress::Done), "page {at}");
    }
    fencing
}

fn stored(page: u16, n: u8) -> Entry {
    entry(record().pages, page, n)
}

fn refuses_every_version(fencing: &Fencing, key: &[u8; 32]) -> bool {
    VERSIONS
        .iter()
        .all(|&version| !fencing.admits(key, CacheVersion(version)))
}

/// A fencing whose two acknowledged entries, both of page 1, fill its room.
fn filled(store: &Shared) -> (Client<Shared, MemLog>, Fencing) {
    let mut client = client(store);
    let mut fencing = fenced(&mut client, &session_at(3, 0));
    for n in 1..=2 {
        let step = fencing.cover_page(&mut client, &[stored(1, n)]);
        assert_eq!(step, Ok(Progress::Done), "entry {n}");
    }
    assert_eq!(page(store, 1).entries.len(), 2 * ENTRY_LEN);
    (client, fencing)
}

#[test]
fn an_entry_past_the_room_is_acknowledged_by_the_saturated_write_of_its_own_page() {
    let store = seeded();
    let (mut client, mut fencing) = filled(&store);
    let pages = record().pages;
    let third = stored(0, 1);
    assert_eq!(
        fencing.cover_page(&mut client, &[third]),
        Ok(Progress::Done)
    );
    let written = page(&store, 0);
    assert!(
        written.saturated && written.entries.is_empty(),
        "page 0 is written saturated: {written:?}"
    );
    assert!(fencing.acknowledged_blocks(third));
    assert!(fencing.known_saturated(&key(pages, 0, 9)));
    assert!(refuses_every_version(&fencing, &key(pages, 0, 9)));
    // Page 1 keeps its two entries, and a key of it that no entry names is admitted.
    let kept = page(&store, 1);
    assert!(
        !kept.saturated && kept.entries.len() == 2 * ENTRY_LEN,
        "{kept:?}"
    );
    assert!(!fencing.admits(&key(pages, 1, 2), CacheVersion(7)));
    assert!(fencing.admits(&key(pages, 1, 3), CacheVersion(7)));
    // A later tenure reads the same: page 0 saturated, page 1 with its entries.
    drop((client, fencing));
    let later = fenced(&mut self::client(&store), &session_at(3, 1));
    assert!(later.known_saturated(&key(pages, 0, 9)));
    assert!(!later.admits(&key(pages, 1, 2), CacheVersion(7)));
    assert!(later.admits(&key(pages, 1, 3), CacheVersion(7)));
}

#[test]
fn a_room_saturation_whose_write_has_no_known_outcome_is_written_again_as_the_saturated_page() {
    for commit in [false, true] {
        let store = seeded();
        let (mut client, mut fencing) = filled(&store);
        let pages = record().pages;
        let third = stored(0, 1);
        store.schedule(Arm::Timeout { commit });
        assert_eq!(
            fencing.cover_page(&mut client, &[third]),
            Ok(Progress::Unresolved),
            "commit {commit}"
        );
        assert_eq!(page(&store, 0).saturated, commit);
        assert!(
            refuses_every_version(&fencing, &key(pages, 0, 9)),
            "commit {commit}: the saturation is held ahead of its write"
        );
        assert!(
            !fencing.known_saturated(&key(pages, 0, 9)),
            "commit {commit}"
        );
        let done = (0..3).any(|_| fencing.cover_page(&mut client, &[third]) == Ok(Progress::Done));
        assert!(done, "commit {commit}: the repeat is acknowledged");
        // The repeat merges no entry into the page the first write left unsaturated.
        let written = page(&store, 0);
        assert!(
            written.saturated && written.entries.is_empty(),
            "commit {commit}: {written:?}"
        );
        assert!(
            fencing.known_saturated(&key(pages, 0, 9)),
            "commit {commit}"
        );
    }
}
