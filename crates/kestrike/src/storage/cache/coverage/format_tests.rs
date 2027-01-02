//! A tenure takes a page stored in format 1 only where the page means the same under format 2's placement, and
//! refuses the shard where it does not. Where every page of the shard stood in format 1 and no write of that format
//! was still outstanding, the refusal comes ahead of any write, with every stored page as it stood. On a shard of
//! both formats an earlier pass that read pages of format 2 alone may have raised their fences, and a format-1
//! write that commits behind a pass's read leaves its page beside siblings in format 2 (PLACEMENT).
//!
//! The cases plant each page as bytes built by hand from the record's layout, so the stored format of a page is
//! the one its case names whatever the encoder writes. Their three keys lie where the stored vectors of the page
//! function state, from the reference implementation those vectors name.

use std::num::NonZeroU16;

use super::super::super::store::sim::{Arm, Counting, MemLog, Requests, Shared};
use super::super::super::store::{Client, Item, Key, Outcome, Store, Unavailable, Write};
use super::super::super::store_tests::{record, shard, stored_page};
use super::{Entry, FenceRefused, Fencing, Interval, Progress, Withdraw, encode_entries};
use crate::failover::records::{Namespace, ShardRecord};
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
    assert_eq!(
        sent,
        (3, 2),
        "the fence read both pages and the key past them and wrote both"
    );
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

/// A fence that is turned down at the key one past its count stores no page in another format. Page 0 stands in
/// format 1 and saturated, so it blocks [`MOVES`], which format 1 places on it; page 1 stands fenced and not
/// saturated, and format 2 places [`MOVES`] there. Under the record's count of two the table refuses page 0, as
/// the case above shows. Under a record that counts one page the table takes page 0, since both formats place
/// every key of a one-page shard on it, and the fence is turned down at the key one past that count, where page 1
/// stands. The turn-down leaves page 0 as it was stored: the fence asks that key ahead of the write that would
/// store the page in format 2. So under the count of two again the table still refuses page 0, and no tenure
/// admits the version of [`MOVES`] that the stored page blocks.
///
/// A fence that writes page 0 ahead of its read of that key stores it saturated in format 2, where it blocks the
/// keys that format 2 places on it and [`MOVES`] no longer. It fails the assertion of the stored pages, and under
/// the count of two its fence passes both pages and admits the version.
#[test]
fn a_fence_turned_down_at_the_key_past_its_count_leaves_a_format_1_page_as_it_was_stored() {
    let pages = [
        stored(1, earlier().get(), true, &[]),
        stored(1, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let lowered = ShardRecord {
        pages: NonZeroU16::new(1).unwrap(),
        ..record
    };
    let (fenced, sent) = fence(&store, &lowered);
    assert_eq!(
        fenced.err(),
        Some(FenceRefused::Fence(Withdraw::Malformed { page: 1 })),
        "the key one past the lowered count holds a page that a tenure fenced"
    );
    assert_as_planted(
        &store,
        &pages,
        "a fence turned down at the key past its count",
    );
    assert_eq!(
        sent,
        (2, 0),
        "the fence read page 0 and the key past the count and wrote nothing"
    );
    let (fenced, _) = fence(&store, &record);
    let admitted = (fenced.as_ref()).is_ok_and(|fencing| fencing.admits(&MOVES, CacheVersion(4)));
    assert!(
        !admitted,
        "under the count of two again a tenure admits a version that the stored page blocks"
    );
    assert_eq!(fenced.err(), placement(0));
}

/// Where the fence asks the key one past its count, by the page it is about to write. Over a count that passes,
/// the fence of a one-page shard whose page stands in format 1 and blocks a key, by its saturation or by an
/// entry, asks that key twice: ahead of the write that stores the page in format 2, and behind it as every fence
/// does. The fence of an empty format-1 page, whose write changes no key the stored page blocks, asks once,
/// behind its write. The answer behind the write decides on the road that changes a format as well: where the
/// key is absent at the ask ahead of the write and a page under an earlier tenure's fence stands there once the
/// write of page 0 has committed, the fence is turned down `Malformed` at that key, with page 0 in format 2 under
/// the refused tenure's fence. That is what the two asks leave open: a page written at the key between them.
///
/// A fence that asks ahead of every write of a format-1 page fails the third list, and one that leaves out
/// either ask of the first two fails those. One that sends the read behind the write and lets the answer of the
/// ask ahead stand for it passes the three lists, ends fenced over the page at the key and fails the last
/// outcome.
#[test]
fn the_fence_of_a_format_1_page_that_blocks_a_key_asks_the_key_past_its_count_on_both_sides_of_its_write()
 {
    use super::super::super::store::sim::{Point, Recorder, Request, hooked};
    let sent = |page: Vec<u8>| {
        let (store, record) = planted(&[page]);
        let recorder = Recorder::new(&store);
        let mut client = Client::open(recorder.clone(), MemLog::default()).unwrap();
        recorder.take();
        Fencing::fenced(&mut client, &record, &later(), INTERVALS, ROUNDS)
            .expect("the count passes: the key one past it is absent");
        let requests = recorder.take().into_iter();
        let pages = requests.filter_map(|request| match request {
            Request::Read(Key::Page(_, page)) => Some((false, page)),
            Request::Write(Key::Page(_, page), _) => Some((true, page)),
            _ => None,
        });
        pages.collect::<Vec<(bool, u16)>>()
    };
    let both_sides = [(false, 0), (false, 1), (true, 0), (false, 1)];
    assert_eq!(sent(stored(1, earlier().get(), true, &[])), both_sides);
    let held_entry = [entry(MOVES, 3, 5)];
    assert_eq!(
        sent(stored(1, earlier().get(), false, &held_entry)),
        both_sides
    );
    assert_eq!(
        sent(stored(1, earlier().get(), false, &[])),
        [(false, 0), (true, 0), (false, 1)]
    );
    let (store, record) = planted(&[stored(1, earlier().get(), true, &[])]);
    let raced = store.clone();
    let behind_the_write = hooked(
        &store,
        Key::Page(shard(), 0),
        Point::AfterWrite,
        move || {
            let fenced = stored(2, earlier().get(), false, &[]);
            let created = raced
                .clone()
                .write(&Key::Page(shard(), 1), &Write::Create(fenced));
            assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
        },
    );
    let mut client = Client::open(behind_the_write, MemLog::default()).unwrap();
    let fenced = Fencing::fenced(&mut client, &record, &later(), INTERVALS, ROUNDS);
    assert_eq!(
        fenced.err(),
        Some(FenceRefused::Fence(Withdraw::Malformed { page: 1 })),
        "the read behind the write finds a page that a tenure fenced"
    );
    assert_eq!(
        held(&store, 0),
        (stored(2, later().get(), true, &[]), 2),
        "page 0 stands in format 2 under the refused tenure's fence"
    );
}

/// The ask ahead of the write is a step of the fence, under the fence's bounds. The one page of the shard stands
/// in format 1 and saturated, and the store returns no value for the key one past the count in each of the
/// fence's rounds: the fence ends unresolved at that key, with the page as it was stored and no write sent.
///
/// A fence that writes the page where the key returned no value, or that asks the key once alone under a store
/// with no clock, fails the counts.
#[test]
fn a_fence_whose_store_returns_no_value_for_the_key_past_its_count_writes_no_format_1_page_that_blocks_a_key()
 {
    let pages = [stored(1, earlier().get(), true, &[])];
    let (store, record) = planted(&pages);
    store.schedule(Arm::Pass);
    for _ in 0..ROUNDS {
        store.schedule(Arm::Unavailable);
    }
    let (fenced, sent) = fence(&store, &record);
    store.0.borrow_mut().unschedule();
    assert_eq!(fenced.err(), Some(FenceRefused::Unresolved { page: 1 }));
    assert_eq!(
        sent,
        (1 + ROUNDS, 0),
        "the page read, the key asked in each round, and nothing written"
    );
    assert_as_planted(&store, &pages, "a key that returned no value");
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
    assert_eq!(
        sent,
        (3, 2),
        "the fence read both pages and the key past them and wrote both"
    );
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

/// A shard of one page places every key on page 0 under either format, so its format-1 page is taken whatever
/// blocked set it holds: an entry keeps its versions out, a saturation keeps every version out, and the fence write
/// stores the page in format 2 with what it held. The table answers for the page's placement alone: a format-1 page
/// that reads saturated beside an entry is refused for its form, as malformed, with one read and no write, where
/// the same page in a shard of two answers the table's refusal (the third part).
#[test]
fn a_one_page_shard_takes_its_format_1_page_whatever_it_holds() {
    let held_entry = [entry(MOVES, 3, 5)];
    let pages = [stored(1, earlier().get(), false, &held_entry)];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(
        sent,
        (3, 1),
        "the page read, the key past it read ahead of the page's write and behind it, the page written"
    );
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

    let pages = [stored(1, earlier().get(), true, &held_entry)];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    let malformed = FenceRefused::Fence(Withdraw::Malformed { page: 0 });
    assert_eq!(fenced.err(), Some(malformed));
    assert_eq!(sent, (1, 0));
    assert_as_planted(&store, &pages, "saturated beside an entry");
}

/// A page under the fence of a later tenure deposes the tenure whatever its format: the newer fence is answered
/// ahead of the table of the formats. Page 0 stands in format 1 with an entry, which the table refuses in a shard
/// of two, under a session above the tenure's. The fence answers the newer fence and writes nothing. A check that
/// asked the table first would park the host on a refusal of the shard where the tenure was deposed.
#[test]
fn a_format_1_page_under_a_newer_fence_answers_the_newer_fence_ahead_of_the_table() {
    let newer = session_at(3, 2).get();
    let pages = [
        stored(1, newer, false, &[entry(STAYS, 3, 5)]),
        stored(1, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (fenced, sent) = fence(&store, &record);
    let deposed = Withdraw::NewerFence {
        page: 0,
        fence: newer,
    };
    assert_eq!(fenced.err(), Some(FenceRefused::Fence(deposed)));
    assert_eq!(sent.1, 0, "the fence wrote nothing");
    assert_as_planted(&store, &pages, "a format-1 page under a newer fence");
}

/// The hold asks every page the pass read for its format. A shard of three pages holds one page in format 2 and
/// one empty page in format 1, in either order, and a third page in format 1 that holds an entry and whose read
/// returns no value. The pass read a page of each format and writes neither: the third page can still refuse the
/// shard. The next pass reads it and refuses the shard with every page as planted. A hold that asked the first
/// page it read alone would store both read pages where the page of format 2 comes first.
#[test]
fn a_pass_that_read_both_formats_beside_an_unread_page_writes_nothing() {
    // Under format 1 a key whose first eight bytes read 2 lies on page 2 of 3.
    let mut third = [0; 32];
    third[0] = 2;
    let hashed = stored(2, earlier().get(), false, &[]);
    let prefixed = stored(1, earlier().get(), false, &[]);
    let unread = stored(1, earlier().get(), false, &[entry(third, 1, 1)]);
    for (row, pages) in [
        (
            "format 2 first",
            [hashed.clone(), prefixed.clone(), unread.clone()],
        ),
        ("format 1 first", [prefixed, hashed, unread]),
    ] {
        let (store, record) = planted(&pages);
        let (mut client, requests) = counted(&store);
        let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
        let opened = requests.seen();
        for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
            store.schedule(arm);
        }
        let first = fencing.fence_all(&mut client);
        assert_eq!(first, Ok(Progress::Unresolved), "{row}");
        assert_eq!(
            requests.seen(),
            (opened.0 + 3, opened.1),
            "{row}: the pass read two pages, was refused the third and wrote nothing"
        );
        for at in 0..3 {
            assert!(fencing.known(at).is_none(), "{row}: page {at} is unfenced");
        }
        assert_as_planted(&store, &pages, row);

        let second = fencing.fence_all(&mut client);
        assert_eq!(second, Err(Withdraw::Placement { page: 2 }), "{row}");
        assert_eq!(requests.seen().1, opened.1, "{row}: no write went out");
        assert_as_planted(&store, &pages, row);
    }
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

/// Every page check stands ahead of the width. Over three format-1 pages of which the last reads saturated, a pass
/// at a width of one reads all three and refuses the shard at page 2, which lies beyond the one page it would
/// write. It sends no write, and every page stands as planted. A pass that checked only the pages its width lets
/// it write would store page 0 in format 2 beside the refused page.
#[test]
fn a_page_beyond_the_write_width_refuses_the_shard_ahead_of_any_write() {
    let pages = [
        stored(1, earlier().get(), false, &[]),
        stored(1, earlier().get(), false, &[]),
        stored(1, earlier().get(), true, &[]),
    ];
    let (store, record) = planted(&pages);
    let (mut client, requests) = counted(&store);
    let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
    let opened = requests.seen();
    let passed = fencing.fence_pages(&mut client, &[0, 1, 2], 1, super::ONE_ASK);
    assert_eq!(passed.map(|_| ()), Err(Withdraw::Placement { page: 2 }));
    assert_eq!(
        requests.seen(),
        (opened.0 + 3, opened.1),
        "no write went out"
    );
    assert_as_planted(&store, &pages, "a width of one");
}

/// The hold asks every page the pass read, not the pages its width lets it write. The shard holds an empty page
/// of format 2, one of format 1 and a third whose read returns no value. A pass at a width of one read a format-1
/// page beside an unread one, so it is held and writes nothing. A hold that asked only the one page the width
/// would write, page 0 in page order, would store it while page 2 can still refuse the shard.
#[test]
fn a_pass_at_a_narrow_width_is_held_by_a_format_1_page_it_would_not_write() {
    let pages = [
        stored(2, earlier().get(), false, &[]),
        stored(1, earlier().get(), false, &[]),
        stored(2, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let (mut client, requests) = counted(&store);
    let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
    let opened = requests.seen();
    for arm in [Arm::Pass, Arm::Pass, Arm::Unavailable] {
        store.schedule(arm);
    }
    let passed = fencing
        .fence_pages(&mut client, &[0, 1, 2], 1, super::ONE_ASK)
        .unwrap();
    assert!(passed.held_back && passed.prefixed && !passed.every);
    assert_eq!((passed.written, passed.unread, passed.unfenced), (0, 1, 3));
    assert_eq!(
        requests.seen(),
        (opened.0 + 3, opened.1),
        "no write went out"
    );
    assert_as_planted(&store, &pages, "a width of one");
}

/// A store that applies every parked write ahead of the first write it is handed, so a write that an earlier
/// writer sent and whose reply was unknown commits between a fence pass's reads and its writes.
struct Late(Shared);

impl Store for Late {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.0.release();
        self.0.write(key, write)
    }

    fn namespace(&self) -> Namespace {
        self.0.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.0.request_us()
    }
}

/// The fence's converting write is conditioned on the version the pass read, which is what the one race PLACEMENT
/// states rests on. Both pages of a shard stand empty in format 1, and a write of page 1 with an entry, which an
/// earlier tenure of format 1 sent, is still outstanding: its reply was unknown. It commits behind the pass's reads
/// and ahead of its writes. The pass's write of page 1 then fails its condition, so the page holds the late
/// write's entry in format 1 beside page 0 in format 2. The next pass reads page 1 and refuses the shard: no entry
/// of the late write is lost, and the tenure serves nothing. A converting write that carried no condition would
/// store the empty page it read over the late entry and end the fence done.
#[test]
fn a_late_format_1_write_fails_the_converting_write_and_keeps_its_entry() {
    let pages = [
        stored(1, earlier().get(), false, &[]),
        stored(1, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&pages);
    let key = Key::Page(shard(), 1);
    let late = stored(1, earlier().get(), false, &[entry(LAST, 1, 1)]);
    let write = Write::Exact {
        expect: store.0.borrow().current(&key).unwrap().version,
        value: late.clone(),
    };
    store.schedule(Arm::Hold);
    let sent = store.clone().write(&key, &write);
    assert_eq!(sent, Outcome::Unknown, "the earlier write is outstanding");
    assert_as_planted(&store, &pages, "ahead of the pass");

    let mut client = Client::open(Late(store.clone()), MemLog::default()).unwrap();
    let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Unresolved));
    let converted = stored(2, later().get(), false, &[]);
    assert_eq!(held(&store, 0), (converted, 2));
    assert_eq!(held(&store, 1), (late.clone(), 2), "the late entry stands");

    let refused = Err(Withdraw::Placement { page: 1 });
    assert_eq!(fencing.fence_all(&mut client), refused);
    assert!(fencing.coverage().is_none(), "the tenure serves nothing");
    assert_eq!(held(&store, 1), (late, 2));
}
