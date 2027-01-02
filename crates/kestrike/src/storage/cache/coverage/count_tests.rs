//! A page of format 3 names the page count under which it was written, and a tenure takes it only under that
//! count: a shard record whose count was changed behind a whole fence is turned away at the first page the tenure
//! reads, ahead of any page write, and opens again once its count is put back. The empty page that no tenure
//! fenced passes under every count. A page of format 1 or 2 names no count, and the fence write that stores it in
//! format 3 holds as a format-1 page's does (PLACEMENT) and saturates a page that fills its cap (PAGE-CAP).
//!
//! The cases plant each page as bytes built by hand from the record's layout, as the cases of the formats do.
//! Their keys lie where the stored vectors of the page function state: the key `0, 1, ..., 31` on page 3 of 4,
//! page 0 of 3 and page 1 of 2, the all-zero key on page 2 of 4, page 1 of 3 and page 0 of 2, and the all-ones key
//! on page 1 of 4, page 2 of 3 and page 1 of 2.

use std::num::{NonZeroU16, NonZeroU32};

use super::super::super::store::sim::{Arm, MemLog, Shared};
use super::super::super::store::{Client, Key, Outcome, Refusal, Store, StoreError, Write};
use super::super::super::store_tests::{client, counted_page, record, shard};
use super::format_tests::{
    INTERVALS, LAST, Late, MOVES, ROUNDS, STAYS, assert_as_planted, counted, earlier, entry, fence,
    held, later, planted, stored, written,
};
use super::{Counts, Entry, FenceRefused, Fencing, Progress, Withdraw, page_len, page_of};
use crate::failover::records::{CodecError, Record, ShardRecord};
use crate::storage::{CacheVersion, session_at};

fn pages(count: u16) -> NonZeroU16 {
    NonZeroU16::new(count).unwrap()
}

/// The refusal of a fence that the table of the formats ended at page `page`, which names `named` pages under a
/// record of `record` pages.
fn counts(page: u16, named: u16, record: u16) -> Option<FenceRefused> {
    let counts = Some(Counts {
        page: pages(named),
        record: pages(record),
    });
    Some(FenceRefused::Fence(Withdraw::Placement { page, counts }))
}

/// Four pages that a tenure fenced whole under a record of four pages, in format 3. The last holds one entry: an
/// acknowledged invalidation of versions 3 to 5 of [`MOVES`], which lies on page 3 of 4.
fn fenced_under_four() -> [Vec<u8>; 4] {
    let fenced = |entries: &[Entry]| written(4, earlier().get(), false, entries);
    assert_eq!(page_of(&MOVES, pages(4)), 3);
    [
        fenced(&[]),
        fenced(&[]),
        fenced(&[]),
        fenced(&[entry(MOVES, 3, 5)]),
    ]
}

/// `record` with `count` pages: the shard record as a writer outside the product left it.
fn recounted(record: &ShardRecord, count: u16) -> ShardRecord {
    ShardRecord {
        pages: pages(count),
        ..*record
    }
}

/// A record whose count was changed behind a whole fence is turned away at page 0, with the count the page names
/// and the record's in the refusal, no write, and every page as it stood: lowered by one, lowered to one, and
/// raised by one. Under a count of three [`MOVES`] lies on page 0 and under one on the one page, and neither holds
/// its entry. A table that took every page of format 3, as it takes every page of format 2, would fence the
/// pages below the lowered count and admit version 4 of the key, which the invalidation on page 3 covers; one
/// that compared the count for pages with an entry alone would take page 0, which holds none.
#[test]
fn a_record_whose_count_was_changed_behind_a_whole_fence_is_turned_away_ahead_of_any_write() {
    for (count, read) in [(3, Some(3)), (1, Some(1)), (5, None)] {
        let stood = fenced_under_four();
        let (store, record) = planted(&stood);
        let changed = recounted(&record, count);
        assert_ne!(page_of(&MOVES, changed.pages), 3, "{count} pages");
        let (fenced, sent) = fence(&store, &changed);
        let refused = fenced.err();
        assert_eq!(refused, counts(0, 4, count), "{count} pages");
        let text = format!("{:?}", refused.unwrap());
        let both = format!("counts: Some(Counts {{ page: 4, record: {count} }})");
        assert!(text.contains(&both), "{text}");
        assert_eq!(sent.1, 0, "{count} pages: the fence wrote nothing");
        if let Some(read) = read {
            assert_eq!(sent.0, read, "{count} pages: one group of reads");
        }
        assert_as_planted(&store, &stood, "a changed count");
    }
}

/// The store double's own write of `record` over the stored shard record: a writer outside the product, since the
/// store client refuses a successor that changes the page count (`SuccessorRule::Pages`).
fn replace_record(store: &Shared, record: &ShardRecord) {
    let key = Key::Shard(record.shard);
    let expect = store.0.borrow().current(&key).unwrap().version;
    let write = Write::Exact {
        expect,
        value: record.encode(),
    };
    let written = store.clone().write(&key, &write);
    assert!(matches!(written, Outcome::Committed(_)), "{written:?}");
}

/// The history of a lowered count. A shard is created with four pages, a tenure fences it and acknowledges an
/// invalidation of versions 3 to 5 of [`MOVES`], on the last page. A writer outside the product lowers the
/// record's count to three. The next tenure is turned away at page 0 with both counts, writes no page and holds
/// no coverage, so it serves nothing. A person then puts the record's count back: the tenure behind that fences
/// every page, and the invalidation still holds. A fence that compared no count would end fenced over three pages
/// and admit version 4, since the key lies on page 0 of 3, which holds no entry: the object an acknowledged
/// invalidation covers would be served.
#[test]
fn an_acknowledged_invalidation_on_the_last_page_holds_behind_a_lowered_count_and_the_count_put_back()
 {
    let four = recounted(&record(), 4);
    let store = Shared::new();
    let mut owner = client(&store);
    owner.create_shard(four).unwrap();
    let mut first = Fencing::fenced(&mut owner, &four, &earlier(), INTERVALS, ROUNDS).unwrap();
    let invalidated = entry(MOVES, 3, 5);
    assert_eq!(page_of(&MOVES, four.pages), 3, "the last page of four");
    let acknowledged = first.cover_page(&mut owner, &[invalidated]);
    assert_eq!(acknowledged, Ok(Progress::Done), "the invalidation");
    let stood: Vec<_> = (0..4).map(|at| held(&store, at)).collect();

    let three = recounted(&four, 3);
    assert_eq!(page_of(&MOVES, three.pages), 0, "page 0 of three");
    replace_record(&store, &three);
    let (fenced, sent) = fence(&store, &three);
    assert_eq!(fenced.err(), counts(0, 4, 3));
    assert_eq!(sent, (3, 0), "the fence read one group and wrote nothing");
    for at in 0..4 {
        assert_eq!(held(&store, at), stood[usize::from(at)], "page {at}");
    }

    replace_record(&store, &four);
    let (fenced, sent) = fence(&store, &four);
    assert_eq!(sent, (4, 4), "the fence read four pages and wrote four");
    let fencing = fenced.unwrap();
    for version in [3, 4, 5] {
        assert!(!fencing.admits(&MOVES, CacheVersion(version)), "{version}");
    }
    assert!(fencing.admits(&MOVES, CacheVersion(6)));
    let last = written(4, later().get(), false, &[invalidated]);
    assert_eq!(held(&store, 3).0, last, "the last page keeps its entry");
}

/// A creation that was cut under one count and ran again under another leaves a shard that opens. The first call,
/// for a record of four pages, creates pages 0 and 1 and ends with no reply for page 2. The second, for a record
/// of two pages, finds both pages empty at their first version, under the count of four, passes them and creates
/// the shard record. The first tenure takes both pages, since the empty page that no tenure fenced blocks nothing
/// under any count, and stores each under the record's count of two. A creation that compared the count it found
/// would refuse the second call, and a table that took a page of format 3 under its record's count alone would
/// turn the shard away at its first start.
#[test]
fn a_creation_cut_under_one_count_and_run_again_under_another_opens() {
    let (four, two) = (recounted(&record(), 4), recounted(&record(), 2));
    let store = Shared::new();
    let mut creator = client(&store);
    for arm in [Arm::Pass, Arm::Pass, Arm::Timeout { commit: false }] {
        store.schedule(arm);
    }
    let cut = creator.create_shard(four).map(drop);
    assert_eq!(cut, Err(StoreError::Unknown));
    let under_four = counted_page(4, 0, false, &[]);
    for at in 0..2 {
        assert_eq!(held(&store, at), (under_four.clone(), 1), "page {at}");
    }
    assert!(store.0.borrow().current(&Key::Page(shard(), 2)).is_none());

    let created = client(&store).create_shard(two).unwrap();
    assert_eq!(created.value(), &two);
    for at in 0..2 {
        assert_eq!(held(&store, at), (under_four.clone(), 1), "page {at}");
    }
    let (fenced, sent) = fence(&store, &two);
    assert_eq!(sent, (2, 2), "the fence read both pages and wrote both");
    assert!(fenced.unwrap().admits(&MOVES, CacheVersion(4)));
    for at in 0..2 {
        let stored = written(2, later().get(), false, &[]);
        assert_eq!(held(&store, at), (stored, 2), "page {at}");
    }
}

/// A fenced page under another count is refused also where it holds no entry and is not saturated. The one page
/// of the shard stands under a tenure's fence and the count of four, with no entry. The tenure that fenced it
/// served under four pages, and an invalidation it acknowledged can lie on a page that a fence under one page does
/// not read. A table that took every empty unsaturated page, as it takes one of format 1, would fence it.
#[test]
fn a_fenced_page_with_no_entry_is_refused_under_another_count() {
    let stood = [written(4, earlier().get(), false, &[])];
    let (store, record) = planted(&stood);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(fenced.err(), counts(0, 4, 1));
    assert_eq!(sent, (1, 0), "the fence read the page and wrote nothing");
    assert_as_planted(&store, &stood, "a fenced page with no entry");
}

/// The hold asks every page that the fence write would store otherwise than it stands: a page of format 2, and
/// the empty page of format 3 under another count. A shard of three pages holds two such pages and a third, under
/// a tenure's fence and the count of four, whose read returns no value. The pass that read the two writes neither:
/// the third page can still turn the shard away. The next pass reads it and refuses the shard, with every page as
/// planted, so the record's count put back finds each page under the count it named. A hold that asked for pages
/// of format 1 alone would store the two read pages under the count of three, and behind the count put back to
/// four the shard would be turned away at them.
#[test]
fn a_pass_that_read_a_page_to_convert_beside_an_unread_page_writes_nothing() {
    let fenced = written(4, earlier().get(), false, &[entry(STAYS, 3, 5)]);
    for (row, unfenced) in [
        ("format 2", stored(2, 0, false, &[])),
        ("format 3 under another count", written(4, 0, false, &[])),
    ] {
        let stood = [unfenced.clone(), unfenced, fenced.clone()];
        let (store, record) = planted(&stood);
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
        assert_as_planted(&store, &stood, row);

        let second = fencing.fence_all(&mut client);
        let counts = Some(Counts {
            page: pages(4),
            record: pages(3),
        });
        assert_eq!(
            second,
            Err(Withdraw::Placement { page: 2, counts }),
            "{row}"
        );
        assert_eq!(requests.seen().1, opened.1, "{row}: no write went out");
        assert_as_planted(&store, &stood, row);
    }
}

/// A page of format 3 that names a count of zero does not decode, so the fence that reads it withdraws on the
/// codec's refusal of the field and writes nothing. A decoder that took the count as it stood would hand the
/// table a page under no count at all.
#[test]
fn a_page_of_format_3_with_a_zero_count_ends_the_fence_as_a_page_that_does_not_decode() {
    let stood = [
        counted_page(0, earlier().get(), false, &[]),
        written(2, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&stood);
    let (fenced, sent) = fence(&store, &record);
    let undecodable = Withdraw::Store(StoreError::Codec(CodecError::Field));
    assert_eq!(fenced.err(), Some(FenceRefused::Fence(undecodable)));
    assert_eq!(sent.1, 0, "the fence wrote nothing");
    assert_as_planted(&store, &stood, "a zero count");
}

/// A shard whose pages an earlier build fenced in format 2 is taken whole, whatever its pages hold, and each fence
/// write stores its page in format 3 under the record's count with what it held: an entry keeps its versions out
/// and a saturation keeps every version out. A table that refused a page for naming no count would turn away
/// every shard that build fenced.
#[test]
fn a_shard_of_format_2_is_taken_and_stored_in_format_3_under_the_record_s_count() {
    let held_entry = [entry(STAYS, 3, 5)];
    let stood = [
        stored(2, earlier().get(), false, &held_entry),
        stored(2, earlier().get(), true, &[]),
    ];
    let (store, record) = planted(&stood);
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(sent, (2, 2), "the fence read both pages and wrote both");
    let fencing = fenced.unwrap();
    assert!(!fencing.admits(&STAYS, CacheVersion(4)));
    assert!(fencing.admits(&STAYS, CacheVersion(6)));
    assert!(
        !fencing.admits(&LAST, CacheVersion(6)),
        "page 1 is saturated"
    );
    let stored_again = [
        written(2, later().get(), false, &held_entry),
        written(2, later().get(), true, &[]),
    ];
    for (at, stored_again) in (0..).zip(stored_again) {
        assert_eq!(held(&store, at), (stored_again, 2), "page {at}");
    }
}

/// What the count does not show. A page of format 2 names no count, so a shard whose pages all stand in that
/// format is taken under a lowered count as it was before this format: the tenure fences the three pages below
/// the count and admits version 4 of [`MOVES`], which an invalidation on page 3 of the four covers. The shard's
/// first fence in format 3 is what binds its count. A case that held the refusal here would claim a seal that no
/// byte of a format-2 page carries.
#[test]
fn a_shard_of_format_2_names_no_count_so_a_count_lowered_ahead_of_its_first_fence_in_format_3_passes()
 {
    let fenced = |entries: &[Entry]| stored(2, earlier().get(), false, entries);
    let stood = [
        fenced(&[]),
        fenced(&[]),
        fenced(&[]),
        fenced(&[entry(MOVES, 3, 5)]),
    ];
    let (store, record) = planted(&stood);
    let (fenced, sent) = fence(&store, &recounted(&record, 3));
    assert_eq!(sent, (3, 3), "the fence read three pages and wrote three");
    assert!(fenced.unwrap().admits(&MOVES, CacheVersion(4)));
    assert_eq!(held(&store, 3), (stood[3].clone(), 1), "page 3 is unread");
}

/// Two tenures: the older one, of a build that writes format 2, left a write of page 1 with an entry outstanding,
/// and it commits behind the newer tenure's reads and ahead of its fence writes. The newer tenure's write of page
/// 1 fails its condition, so the page holds the late entry in format 2 beside page 0 in format 3. A page of format
/// 2 is one the table takes, so the next pass reads it and fences it with its entry, in format 3: the late
/// invalidation is carried, and its versions stay out. A converting write that carried no condition would store
/// the empty page it read over the late entry.
#[test]
fn a_late_format_2_write_ahead_of_the_fence_write_fails_it_and_its_entry_is_carried() {
    let stood = [
        stored(2, earlier().get(), false, &[]),
        stored(2, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&stood);
    let key = Key::Page(shard(), 1);
    let late = stored(2, earlier().get(), false, &[entry(LAST, 1, 1)]);
    let write = Write::Exact {
        expect: store.0.borrow().current(&key).unwrap().version,
        value: late.clone(),
    };
    store.schedule(Arm::Hold);
    let sent = store.clone().write(&key, &write);
    assert_eq!(sent, Outcome::Unknown, "the earlier write is outstanding");

    let mut client = Client::open(Late(store.clone()), MemLog::default()).unwrap();
    let mut fencing = Fencing::new(&record, &later(), INTERVALS).unwrap();
    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Unresolved));
    let converted = written(2, later().get(), false, &[]);
    assert_eq!(held(&store, 0), (converted, 2));
    assert_eq!(held(&store, 1), (late, 2), "the late entry stands");

    assert_eq!(fencing.fence_all(&mut client), Ok(Progress::Done));
    assert!(!fencing.admits(&LAST, CacheVersion(1)), "the late entry");
    let carried = written(2, later().get(), false, &[entry(LAST, 1, 1)]);
    assert_eq!(held(&store, 1), (carried, 3));
}

/// Two tenures: the older one's write of page 1 in format 2 arrives behind the newer tenure's fence. It names the
/// version the older tenure read, which the fence write replaced, so the store refuses it on its condition: the
/// page stands in format 3 under the newer tenure's fence and the record's count, and the late entry, which no
/// one was told of, is in no page. A store write that carried no version would put a page of format 2 under the
/// older fence over the fenced page.
#[test]
fn a_late_format_2_write_behind_the_fence_fails_its_condition_and_the_page_keeps_its_count() {
    let stood = [
        stored(2, earlier().get(), false, &[]),
        stored(2, earlier().get(), false, &[]),
    ];
    let (store, record) = planted(&stood);
    let key = Key::Page(shard(), 1);
    let read = store.0.borrow().current(&key).unwrap().version;
    let (fenced, sent) = fence(&store, &record);
    assert_eq!(sent, (2, 2));
    let fencing = fenced.unwrap();
    let late = Write::Exact {
        expect: read,
        value: stored(2, earlier().get(), false, &[entry(LAST, 1, 1)]),
    };
    let refused = Outcome::NotCommitted(Refusal::Condition);
    assert_eq!(store.clone().write(&key, &late), refused);
    let fenced = written(2, later().get(), false, &[]);
    assert_eq!(held(&store, 1), (fenced, 2));
    assert!(fencing.admits(&LAST, CacheVersion(1)));
}

/// A page of an earlier format that fills its cap is stored saturated, and the invalidation it held still holds.
/// The one page of the shard stands in format 1 or 2 with two entries, 115 bytes, and takes 117 in format 3. Under
/// a cap of 118 bytes, one above that form, and of 117, at it, the fence write keeps the two entries. Under a cap
/// of 116 bytes, one below it, and of 115, the page's own length, the fence write stores the page saturated: it
/// drops the entries, and what they said holds by the saturation, which blocks every version of every key on the
/// page, so each older version of each such key is a miss from then on. That happens once for a page, at the
/// first fence write that stores it in format 3, and the next tenure fences the page as it stands. A fence write
/// that stored the entries it read would leave a page above the cap, which the next read refuses as malformed,
/// and one that dropped an entry to fit would admit a version that somebody was told is invalid.
#[test]
fn a_page_of_an_earlier_format_that_fills_its_cap_is_stored_saturated_and_its_invalidation_holds() {
    let two = [entry(MOVES, 3, 5), entry(STAYS, 7, 7)];
    assert_eq!((page_len(0), page_len(2)), (21, 117));
    for format in [1, 2] {
        for (cap, saturated) in [(115, true), (116, true), (117, false), (118, false)] {
            let row = format!("format {format} under a cap of {cap} bytes");
            let stood = [stored(format, earlier().get(), false, &two)];
            assert_eq!(stood[0].len(), 115, "{row}");
            let (store, record) = planted(&stood);
            let capped = ShardRecord {
                page_cap: NonZeroU32::new(cap).unwrap(),
                ..record
            };
            let (fenced, sent) = fence(&store, &capped);
            assert_eq!(sent, (1, 1), "{row}");
            let fencing = fenced.unwrap();
            for (key, version) in [(MOVES, 4), (STAYS, 7)] {
                assert!(!fencing.admits(&key, CacheVersion(version)), "{row}");
            }
            assert_eq!(fencing.admits(&MOVES, CacheVersion(6)), !saturated, "{row}");
            let kept: &[Entry] = if saturated { &[] } else { &two };
            let stored_again = written(1, later().get(), saturated, kept);
            assert_eq!(held(&store, 0), (stored_again, 2), "{row}");

            let mut next = client(&store);
            let third = session_at(3, 2);
            let again = Fencing::fenced(&mut next, &capped, &third, INTERVALS, ROUNDS);
            let again = again.expect("the next tenure fences the page");
            assert!(!again.admits(&MOVES, CacheVersion(4)), "{row}");
        }
    }
}
