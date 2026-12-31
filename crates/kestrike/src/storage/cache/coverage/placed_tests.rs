//! A held entry carries the page of its key from its hold to its page write ([`Placed`]), and a page write
//! carries entries of one page alone, each placed under the shard's page count ([`Carried`]). The write asks no
//! page again: it refuses an entry of another page, and an entry placed under another page count, by the words the
//! entry carries, in every build.
//!
//! The keys and their pages are the stored reference vectors of the page function (`placement_tests::VECTORS`):
//! the all-zero key lies on page 0 of 2 and on page 1 of 3, and the key `0, 1, ..., 31` on page 1 of 2.

use std::num::NonZeroU16;

use super::placement_tests::{COUNTS, VECTORS};
use super::{Carried, Entry, Fencing, Interval, Placed, Progress};
use crate::failover::records::ShardRecord;
use crate::storage::store::sim::Shared;
use crate::storage::store_tests::{client, record};
use crate::storage::{CacheVersion, session_at};

fn pages(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

/// The entry of stored vector `row` over versions 3 to 5.
fn entry(row: usize) -> Entry {
    let interval = Interval::new(CacheVersion(3), CacheVersion(5)).unwrap();
    (*VECTORS[row].0, interval)
}

/// A fencing with every page fenced, over a new shard of `count` pages.
fn fenced(count: u16) -> Fencing {
    let settings = ShardRecord {
        pages: pages(count),
        ..record()
    };
    let mut client = client(&Shared::new());
    client.create_shard(settings).unwrap();
    let mut fencing = Fencing::new(&settings, &session_at(3, 0), 4).unwrap();
    for page in 0..count {
        assert_eq!(fencing.fence(&mut client, page), Ok(Progress::Done));
    }
    fencing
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
