//! A tenure takes a page stored in format 1 only where the page means the same under format 2's placement, and
//! refuses the shard, ahead of any write and with every stored page as it stood, where it does not.
//!
//! The cases plant each page as bytes built by hand from the record's layout, so the stored format of a page is
//! the one its case names whatever the encoder writes. Their three keys lie where the stored vectors of the page
//! function state, from the reference implementation those vectors name.

use std::num::NonZeroU16;

use super::super::super::store::sim::{Arm, Counting, MemLog, Requests, Shared};
use super::super::super::store::{Client, Key, Outcome, Store, Write};
use super::super::super::store_tests::{record, shard, stored_page};
use super::{Entry, FenceRefused, Fencing, Interval, Progress, Withdraw, encode_entries};
use crate::failover::records::ShardRecord;
use crate::storage::{CacheVersion, Session, session_at};

const INTERVALS: usize = 4;
const ROUNDS: usize = 2;

/// The key `0, 1, ..., 31`. Format 1 places it on page 0 of 2: its first eight bytes read `0x0706050403020100`,
/// an even number. Format 2 places it on page 1 of 2: its word is `0x64f7b81ac0c029d7`, an odd number.
const MOVES: [u8; 32] = {
    let mut key = [0; 32];
    let mut at = 0;
    while at < 32 {
        key[at] = at as u8;
        at += 1;
    }
    key
};

/// The all-zero key, on page 0 of 2 under both formats: its first eight bytes read 0 and its word is
/// `0xea95d2a2102fe582`.
const STAYS: [u8; 32] = [0; 32];

/// The all-ones key, on page 1 of 2 under both formats: its first eight bytes read `u64::MAX` and its word is
/// `0xf34a022d06f956f5`.
const LAST: [u8; 32] = [0xff; 32];

fn earlier() -> Session {
    session_at(3, 0)
}

fn later() -> Session {
    session_at(3, 1)
}

fn entry(key: [u8; 32], low: u64, high: u64) -> Entry {
    (
        key,
        Interval::new(CacheVersion(low), CacheVersion(high)).unwrap(),
    )
}

/// The bytes of a page stored in format `version` with `entries`, from the layout's hand-built bytes.
fn stored(version: u16, fence: u64, saturated: bool, entries: &[Entry]) -> Vec<u8> {
    stored_page(version, fence, saturated, &encode_entries(entries))
}

/// A store holding the shard's pages as `pages` gives their bytes, each by a direct store write, and the record
/// of a shard of that many pages.
fn planted(pages: &[Vec<u8>]) -> (Shared, ShardRecord) {
    let store = Shared::new();
    for (at, bytes) in (0..).zip(pages) {
        let created = store
            .clone()
            .write(&Key::Page(shard(), at), &Write::Create(bytes.clone()));
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
    let record = ShardRecord {
        pages: NonZeroU16::new(pages.len() as u16).unwrap(),
        ..record()
    };
    (store, record)
}

/// A client of `store` with the count of the reads and writes it sends.
fn counted(store: &Shared) -> (Client<Counting<Shared>, MemLog>, Requests) {
    let requests = Requests::default();
    let counting = Counting {
        store: store.clone(),
        requests: requests.clone(),
    };
    (Client::open(counting, MemLog::default()).unwrap(), requests)
}

/// The bytes `store` holds for page `at` and the count of the writes that committed on it.
fn held(store: &Shared, at: u16) -> (Vec<u8>, usize) {
    let key = Key::Page(shard(), at);
    let store = store.0.borrow();
    (
        store.current(&key).unwrap().value.clone(),
        store.commit_count(&key),
    )
}

/// The tenure of [`later`] fences the shard of `record` over `store`: the outcome, and the reads and writes the
/// fence sent.
fn fence(store: &Shared, record: &ShardRecord) -> (Result<Fencing, FenceRefused>, (usize, usize)) {
    let (mut client, requests) = counted(store);
    let opened = requests.seen();
    let fenced = Fencing::fenced(&mut client, record, &later(), INTERVALS, ROUNDS);
    let (reads, writes) = requests.seen();
    (fenced, (reads - opened.0, writes - opened.1))
}

/// The refusal of a fence that the table of the formats ended at page `page`.
fn placement(page: u16) -> Option<FenceRefused> {
    Some(FenceRefused::Fence(Withdraw::Placement { page }))
}

/// Each page of `pages` stands in `store` as it was planted: its bytes, and one commit, the plant's.
fn assert_as_planted(store: &Shared, pages: &[Vec<u8>], row: &str) {
    for (at, bytes) in (0..).zip(pages) {
        assert_eq!(held(store, at), (bytes.clone(), 1), "{row}: page {at}");
    }
}

/// An ordinary entry of a format-1 page names a key that format 2 places on another page. The fence refuses the
/// shard at that page's read by the withdrawal of its own and writes none: both pages stand as stored. A fence
/// that took the page would hold the entry on a page its key does not lie on. The fence reads its pages a group at
/// a time and a group holds sixteen pages or more, so page 1's read went out with page 0's.
#[test]
fn a_format_1_page_whose_entry_would_change_page_refuses_the_shard_ahead_of_any_write() {
    let pages = [
        stored(1, earlier().get(), false, &[entry(MOVES, 3, 5)]),
        stored(1, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(fenced.err(), placement(0));
    assert_eq!(sent, (2, 0), "the fence read one group and wrote nothing");
    assert_as_planted(&store, &pages, "an entry that would change page");
}

/// Empty unsaturated pages of format 1 block nothing under either placement, so the fence takes them: each fence
/// write stores its page in format 2 under the tenure's fence, and the tenure serves.
#[test]
fn an_empty_format_1_page_is_taken_and_its_fence_write_stores_format_2() {
    let pages = [
        stored(1, earlier().get(), false, &[]),
        stored(1, 0, false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(sent, (2, 2), "the fence read both pages and wrote both");
    let fencing = fenced.unwrap();
    for key in [MOVES, STAYS, LAST] {
        assert!(fencing.admits(&key, CacheVersion(4)), "{key:?}");
    }
    for at in 0..2 {
        let written = stored(2, later().get(), false, &[]);
        assert_eq!(held(&store, at), (written, 2), "page {at}");
    }
}

/// A saturated page of format 1 blocks every key that format 1 places on it and names none. [`MOVES`] is such a
/// key on page 0 of 2, and format 2 places it on page 1, which is not saturated: a fence that took the page would
/// admit a version the stored page blocks. The fence refuses the shard and writes nothing.
#[test]
fn a_saturated_format_1_page_refuses_the_shard_since_a_key_it_blocks_would_move() {
    let pages = [
        stored(1, earlier().get(), true, &[]),
        stored(1, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(fenced.err(), placement(0));
    assert_eq!(sent, (2, 0), "the fence read one group and wrote nothing");
    assert_as_planted(&store, &pages, "a saturated page");
}

/// A shard whose pages stand in both formats. Beside a format-2 page that holds an entry, an empty format-1 page
/// is taken: the tenure fences both, stores both in format 2 and keeps the entry's versions out (the first part).
/// A format-1 page that holds an entry refuses the shard where it is read, behind the format-2 page's read and
/// ahead of any write, though format 2 places its key on the same page: the table reads the page's format, its
/// emptiness and the page count, and places no entry (the second part).
#[test]
fn mixed_formats_are_taken_where_each_format_1_page_is_empty_and_refused_otherwise() {
    let held_entry = [entry(STAYS, 3, 5)];
    let pages = [
        stored(2, earlier().get(), false, &held_entry),
        stored(1, 0, false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(sent, (2, 2), "the fence read both pages and wrote both");
    let fencing = fenced.unwrap();
    assert!(!fencing.admits(&STAYS, CacheVersion(4)));
    assert!(fencing.admits(&STAYS, CacheVersion(6)));
    assert!(fencing.admits(&LAST, CacheVersion(4)));
    let written = [
        stored(2, later().get(), false, &held_entry),
        stored(2, later().get(), false, &[]),
    ];
    for (at, written) in (0..).zip(written) {
        assert_eq!(held(&store, at), (written, 2), "page {at}");
    }

    let pages = [
        stored(2, earlier().get(), false, &held_entry),
        stored(1, earlier().get(), false, &[entry(LAST, 1, 1)]),
    ];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(fenced.err(), placement(1));
    assert_eq!(sent, (2, 0), "the fence read both pages and wrote nothing");
    assert_as_planted(
        &store,
        &pages,
        "a format-1 page with an entry beside a format-2 page",
    );
}

/// A shard of one page places every key on page 0 under either format, so its format-1 page is taken whatever it
/// holds: an entry keeps its versions out, a saturation keeps every version out, and the fence write stores the
/// page in format 2 with what it held.
#[test]
fn a_one_page_shard_takes_its_format_1_page_whatever_it_holds() {
    let held_entry = [entry(MOVES, 3, 5)];
    let pages = [stored(1, earlier().get(), false, &held_entry)];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(sent, (1, 1));
    let fencing = fenced.unwrap();
    assert!(!fencing.admits(&MOVES, CacheVersion(4)));
    assert!(fencing.admits(&MOVES, CacheVersion(6)));
    let written = stored(2, later().get(), false, &held_entry);
    assert_eq!(held(&store, 0), (written, 2));

    let pages = [stored(1, earlier().get(), true, &[])];
    let (store, record) = planted(&pages);
    let (fenced, _) = fence(&store, &record);
    let fencing = fenced.unwrap();
    for key in [MOVES, STAYS, LAST] {
        assert!(!fencing.admits(&key, CacheVersion(4)), "{key:?}");
    }
    let written = stored(2, later().get(), true, &[]);
    assert_eq!(held(&store, 0), (written, 2));
}

/// A shard in format 1 whose page 1 cannot be read. Page 0 is empty, so the table takes it, and the pass that
/// read it alone writes nothing: its fence write would store the page in format 2 while the unread page may still
/// refuse the shard. The next pass reads page 1, which holds an entry, and refuses the shard with both pages as
/// stored (the first part). Where the unread page is empty too, the pass that reads both fences both (the second
/// part). A shard in format 2 keeps the pass as it stands, which
/// `fence_all_reads_on_behind_a_read_that_returns_no_value_and_ends_at_a_store_error` holds: the pages that were
/// read are written while another is unread.
#[test]
fn a_format_1_shard_with_an_unread_page_is_left_unwritten_until_every_page_is_read() {
    for (row, last, refused) in [
        (
            "an entry behind the unread page",
            vec![entry(LAST, 1, 1)],
            true,
        ),
        ("an empty unread page", Vec::new(), false),
    ] {
        let pages = [
            stored(1, earlier().get(), false, &[]),
            stored(1, earlier().get(), false, &last),
        ];
        let (store, record) = planted(&pages);
        let (mut client, requests) = counted(&store);
        let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
        let opened = requests.seen();
        store.schedule(Arm::Pass);
        store.schedule(Arm::Unavailable);
        let first = fencing.fence_all(&mut client);
        assert_eq!(first, Ok(Progress::Unresolved), "{row}");
        assert_eq!(
            requests.seen(),
            (opened.0 + 2, opened.1),
            "{row}: the pass read page 0, was refused page 1 and wrote nothing"
        );
        assert!(fencing.known(0).is_none(), "{row}: page 0 stays unfenced");
        assert_as_planted(&store, &pages, row);

        let second = fencing.fence_all(&mut client);
        if refused {
            assert_eq!(second, Err(Withdraw::Placement { page: 1 }), "{row}");
            assert_eq!(requests.seen(), (opened.0 + 4, opened.1), "{row}");
            assert_as_planted(&store, &pages, row);
        } else {
            assert_eq!(second, Ok(Progress::Done), "{row}");
            assert_eq!(requests.seen(), (opened.0 + 4, opened.1 + 2), "{row}");
            for at in 0..2 {
                let written = stored(2, later().get(), false, &[]);
                assert_eq!(held(&store, at), (written, 2), "{row}: page {at}");
            }
        }
    }
}

/// The hold counts the pages of the shard that are neither fenced nor read in the pass. On a format-1 shard of two
/// empty pages a fence of page 0 alone reads it and writes nothing, since page 1 is unread. A pass that read both
/// writes both; page 1's write ends unknown and uncommitted, so page 0 stands fenced in format 2 and page 1 as
/// planted. A fence of page 1 alone then reads it and writes it: every other page of the shard is fenced. A hold
/// that counted the pass's reads against the shard's pages would hold that fence at every attempt, and one that
/// counted them against the pages the pass asked for would let the fence of one page store it.
#[test]
fn the_hold_counts_every_page_neither_fenced_nor_read_in_the_pass() {
    let pages = [
        stored(1, earlier().get(), false, &[]),
        stored(1, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (mut client, requests) = counted(&store);
    let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
    let opened = requests.seen();
    assert_eq!(fencing.fence(&mut client, 0), Ok(Progress::Unresolved));
    assert_eq!(
        requests.seen(),
        (opened.0 + 1, opened.1),
        "the fence read page 0 and wrote nothing"
    );
    assert_as_planted(&store, &pages, "a fence of page 0 alone");

    let fenced = stored(2, later().get(), false, &[]);
    for arm in [
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Timeout { commit: false },
    ] {
        store.schedule(arm);
    }
    let opened = requests.seen();
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Unresolved));
    assert_eq!(requests.seen(), (opened.0 + 2, opened.1 + 2));
    assert_eq!(held(&store, 0), (fenced.clone(), 2));
    assert_eq!(held(&store, 1), (pages[1].clone(), 1));

    assert_eq!(
        fencing.fence(&mut client, 1),
        Ok(Progress::Done),
        "page 0 is fenced, so the fence of page 1 alone writes it"
    );
    assert_eq!(
        requests.seen(),
        (opened.0 + 3, opened.1 + 3),
        "the fence read page 1 alone and wrote it"
    );
    assert_eq!(held(&store, 1), (fenced, 2));
}
