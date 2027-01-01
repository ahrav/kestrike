//! A held entry carries the page of its key from its hold to its page write ([`Placed`]), and a page write
//! carries entries of one page alone, each placed under the shard's page count ([`Carried`]). The write routes
//! each entry, and each hull of one, by the page the entry carries: it refuses an entry of another page, and an
//! entry placed under another page count, by the words the entry carries, in every build.
//!
//! The keys and their pages are the stored reference vectors of the page function (`placement_tests::VECTORS`):
//! the all-zero key lies on page 0 of 2 and on page 1 of 3, and the key `0, 1, ..., 31` on page 1 of 2 and on
//! page 0 of 3.

use std::num::NonZeroU16;
use std::panic::{AssertUnwindSafe, catch_unwind};

use super::placement_tests::{COUNTS, VECTORS};
use super::{Carried, Entry, Fencing, Interval, Placed, Progress, page_asks};
use crate::failover::records::ShardRecord;
use crate::storage::store::Client;
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store_tests::{client, record};
use crate::storage::{CacheVersion, session_at};

/// The intervals of one key that a page keeps apart under the fencings of these cases.
const BOUND: usize = 4;

fn pages(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

/// The entry of stored vector `row` over versions 3 to 5.
fn entry(row: usize) -> Entry {
    let interval = Interval::new(CacheVersion(3), CacheVersion(5)).unwrap();
    (*VECTORS[row].0, interval)
}

/// A store client and a fencing with every page fenced, over a new shard of `count` pages. The fencing keeps
/// [`BOUND`] intervals a key.
fn tenure(count: u16) -> (Client<Shared, MemLog>, Fencing) {
    let settings = ShardRecord {
        pages: pages(count),
        ..record()
    };
    let mut client = client(&Shared::new());
    client.create_shard(settings).unwrap();
    let mut fencing = Fencing::new(&settings, &session_at(3, 0), BOUND).unwrap();
    for page in 0..count {
        assert_eq!(fencing.fence(&mut client, page), Ok(Progress::Done));
    }
    (client, fencing)
}

/// The fencing of [`tenure`].
fn fenced(count: u16) -> Fencing {
    tenure(count).1
}

/// A placed entry names the page that the stored vectors give its key under each of their page counts, and
/// holds its entry unchanged.
#[test]
fn a_placed_entry_names_the_page_of_its_key_under_its_page_count() {
    for (row, (_, _, on)) in VECTORS.iter().enumerate() {
        for (count, page) in COUNTS.into_iter().zip(*on) {
            let placed = Placed::new(entry(row), pages(count));
            assert_eq!(
                (placed.page(), placed.entry()),
                (page, entry(row)),
                "row {row} of {count}"
            );
        }
    }
}

/// The contract that one write covers one page, through the entry point that asks each entry's page: the all-zero
/// key lies on page 0 of 2 and the key `0, 1, ..., 31` on page 1. An entry point that asked its first entry's
/// page alone and gave that page to the rest would begin a write of page 0 that carries a key of page 1.
#[test]
#[should_panic(expected = "one write covers one page")]
fn a_page_write_refuses_keys_of_two_pages() {
    let mut fencing = fenced(2);
    let _ = fencing.cover_begin(&[entry(0), entry(1)]);
}

/// The same contract for entries that carry their pages: the entries of a write take a placed entry of their
/// own page alone. A write that read its page from its first entry and compared no later one, a stored page
/// trusted with no check, would carry the key of page 1 under page 0.
#[test]
#[should_panic(expected = "one write covers one page")]
fn the_entries_of_a_page_write_refuse_a_placed_entry_of_another_page() {
    let mut carried = Carried::with_capacity(2);
    carried.push(&Placed::new(entry(0), pages(2)));
    carried.push(&Placed::new(entry(1), pages(2)));
}

/// The entries of one write share one page count as they share one page. Placed under three pages the key
/// `0, 1, ..., 31` names page 0, and placed under two pages the all-zero key names page 0 as well, a key that lies
/// on page 1 of three. The second push is refused, and the refused entry stays out of the batch. Entries that
/// compared the page number and not the count would take both, and a write over three pages, which reads the
/// count of its first entry alone, would commit the all-zero key on page 0, where no reader of the key looks.
/// Entries that appended ahead of the comparison would refuse the push and hold the all-zero key all the same,
/// for the next write that reads the batch.
#[test]
fn the_entries_of_a_page_write_refuse_a_placed_entry_of_another_page_count() {
    let (first, second) = (
        Placed::new(entry(1), pages(3)),
        Placed::new(entry(0), pages(2)),
    );
    assert_eq!(
        (first.page(), second.page()),
        (0, 0),
        "premise: both placed entries name page 0"
    );
    let mut carried = Carried::with_capacity(2);
    carried.push(&first);
    let refused = catch_unwind(AssertUnwindSafe(|| carried.push(&second)))
        .expect_err("the second push is refused: its entry was placed under another page count");
    // An assertion with arguments panics with a `String`, and one with a plain message with a `&str`.
    let message = (refused.downcast_ref::<String>().map(String::as_str))
        .or_else(|| refused.downcast_ref::<&str>().copied())
        .expect("the refusal carries its words");
    assert!(message.contains("one write covers one page"), "{message}");
    assert_eq!(
        carried.entries(),
        [entry(1)],
        "the batch holds the first entry alone behind the refusal"
    );
}

/// A stored page belongs to the page count it was asked under. The all-zero key lies on page 0 of 2 and on page 1
/// of 3. A shard's page count never changes, so no entry an owner holds meets a fencing of another count; an
/// entry that did would name the other count's page, and a write that kept no count beside the page would commit
/// the key on page 0 of the three, where no reader of the key looks.
#[test]
#[should_panic(expected = "an entry is placed under the shard's page count")]
fn a_page_write_refuses_an_entry_placed_under_another_page_count() {
    let mut fencing = fenced(3);
    let mut carried = Carried::with_capacity(1);
    carried.push(&Placed::new(entry(0), pages(2)));
    let _ = fencing.cover_begin_carried(&carried);
}

/// The hold refuses such an entry as the write does: the coverage counts an entry on the page it is held under.
#[test]
#[should_panic(expected = "an entry is placed under the shard's page count")]
fn a_hold_refuses_an_entry_placed_under_another_page_count() {
    let mut fencing = fenced(3);
    fencing.hold_placed(&Placed::new(entry(0), pages(2)));
}

/// The start of a carried write routes a hull by the write's page as well, on each page of a shard of two: the
/// all-zero key lies on page 0 and the key `0, 1, ..., 31` on page 1. The page holds [`BOUND`] intervals of the
/// key apart, and the tenure holds, unwritten, one interval that contains them, so its coverage holds that one
/// interval, and the interval the write carries stands apart from it there: the page's merge alone makes the
/// hull, and the hull enters the coverage under the write's page. The carried entry is placed before the count
/// of page asks is read, and the start of its write asks none. The hull ends at version 52: the gap below it is
/// refused once the call returns, and version 53 is still admitted.
///
/// A hull routed by a new ask of its key's page would enter the coverage on the same page, and refuse the same
/// versions, at one ask more; one that took the carried page for page 0 alone would ask for the key of page 1.
/// A hull handed page 0 whatever the write's page would count the key of page 1 on a page that holds none of its
/// intervals. A write that saturated the page in the hull's place would refuse the gap with no ask, and version
/// 53 with it.
#[test]
fn the_start_of_a_carried_write_asks_no_page_for_a_hull_that_only_the_page_makes() {
    for (row, page) in [(0, 0), (1, 1)] {
        let (mut client, mut fencing) = tenure(2);
        let key = *VECTORS[row].0;
        let span = |low: u64| Interval::new(CacheVersion(low), CacheVersion(low + 2)).unwrap();
        for low in [10, 20, 30, 40] {
            assert_eq!(
                fencing.cover_page(&mut client, &[(key, span(low))]),
                Ok(Progress::Done),
                "premise: page {page} holds versions {low} to {} of the key",
                low + 2
            );
        }
        fencing.hold((
            key,
            Interval::new(CacheVersion(10), CacheVersion(42)).unwrap(),
        ));
        let (gap, above) = (CacheVersion(45), CacheVersion(53));
        assert!(
            fencing.admits(&key, gap) && fencing.admits(&key, above),
            "premise: the versions above the held interval are admitted, page {page}"
        );
        let placed = Placed::new((key, span(50)), pages(2));
        assert_eq!(
            placed.page(),
            page,
            "premise: the key of row {row} lies on page {page}"
        );
        let mut carried = Carried::with_capacity(1);
        carried.push(&placed);
        let asked = page_asks();
        let request = fencing.cover_begin_carried(&carried);
        assert_eq!(
            page_asks() - asked,
            0,
            "the start of the write of page {page} asks no page, for its entry or for the hull"
        );
        let request = request
            .expect("premise: the tenure is not withdrawn")
            .expect("premise: every page is fenced");
        assert_eq!(request.page(), page, "the write is of the key's page");
        assert!(
            !fencing.admits(&key, gap),
            "the hull of versions 10 to 52 entered the coverage of page {page} before the write is issued"
        );
        assert!(
            fencing.admits(&key, above),
            "the hull ends at version 52, so version 53 is still admitted on page {page}"
        );
    }
}
