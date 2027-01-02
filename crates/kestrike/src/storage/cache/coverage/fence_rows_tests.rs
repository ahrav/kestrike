//! A fence of every page writes no page where the form check refuses one, and a re-read below the tenure's fence
//! answers the whole regression of its own page.
//!
//! The cases stand apart from `crash_tests.rs`, where their subjects' other cases stand, since the invariants' ledger
//! freezes that file (`frozen_paths` of `verification/invariants/project.yaml`).

use std::num::NonZeroU16;

use super::super::super::store::sim::{Counting, MemLog, Recorder, Request, Requests, Shared};
use super::super::super::store::{
    Client, ITEM_LIMIT, Key, Outcome, Regression, Store, StoreError, Write,
};
use super::super::super::store_tests::{client, page, record, seeded, shard};
use super::tests::interval;
use super::{Fencing, Progress, Withdraw, encode_entries, key_on, page_len};
use crate::failover::records::{CoveragePage, Record, ShardRecord};
use crate::storage::session_at;

const INTERVALS: usize = 4;

/// `fence_all` writes nothing where a page that the store returns is refused for its form. Of three pages the second
/// reads saturated beside one entry of a key of its own, which no other clause of the form check refuses. The fence
/// withdraws as malformed for that page, the store serves a read of each of the three pages and no write, so the page
/// ahead of it, whose read passed its check, stands as created, and so do the refused page and the page behind it. A
/// fence that runs the form check page by page, each ahead of that page's own write, writes page 0.
#[test]
fn a_page_refused_for_its_form_ends_the_fence_of_every_page_with_no_page_written() {
    let three = ShardRecord {
        pages: NonZeroU16::new(3).unwrap(),
        ..record()
    };
    let empty = CoveragePage::default();
    let malformed = CoveragePage {
        saturated: true,
        entries: encode_entries(&[(key_on(1, three.pages, 0), interval(5, 9))]),
        ..empty.clone()
    };
    let stored = [(0, &empty), (1, &malformed), (2, &empty)];
    let store = Shared::new();
    for (at, value) in stored {
        let created = store
            .clone()
            .write(&Key::Page(shard(), at), &Write::Create(value.encode()));
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
    let requests = Requests::default();
    let counting = Counting {
        store: store.clone(),
        requests: requests.clone(),
    };
    let mut counted = Client::open(counting, MemLog::default()).unwrap();
    let mut fencing = Fencing::new(&three, &session_at(3, 1), INTERVALS).unwrap();
    let opened = requests.seen();
    assert_eq!(
        fencing.fence_all(&mut counted),
        Err(Withdraw::Malformed { page: 1 }),
        "page 1 reads saturated and holds an entry"
    );
    assert_eq!(
        requests.seen(),
        (opened.0 + 3, opened.1),
        "behind malformed page 1: a read of each of the three pages and no page write"
    );
    for (at, value) in stored {
        assert!(fencing.known(at).is_none(), "page {at} is unknown");
        assert_eq!(page(&store, at), *value, "page {at} stands as created");
    }
}

/// A re-read of a fenced page that shows a fence below the tenure's session at a higher version is the store
/// regression of that page, whole, on both roads to a re-read: behind a write that fails its condition, and behind
/// one that the store rejects for its size, ahead of the saturated write. Each road runs over page 0 under a fence one
/// below the session, and over page 1 under the session of an activated earlier tenure. The re-reading client holds no
/// mark of the page, so the answer is the fencing's. The page planted is valid in every other respect. The step sends
/// the write and its re-read alone, adopts nothing, and the regression latches. An answer that is the regression of
/// another key fails here, and so does one that names the same page whichever page regressed.
#[test]
fn a_reread_below_the_tenures_fence_names_the_page_it_regressed() {
    let own = session_at(3, 1);
    for (at, fence) in [(0, own.get() - 1), (1, session_at(3, 0).get())] {
        for (road, limit) in [
            ("failed condition", ITEM_LIMIT),
            ("size rejection", page_len(0)),
        ] {
            let row = format!("{road}, page {at}");
            let key = Key::Page(shard(), at);
            let store = seeded();
            let mut fencing = Fencing::new(&record(), &own, INTERVALS).unwrap();
            assert_eq!(fencing.fence_all(&mut client(&store)), Ok(Progress::Done));
            let known = fencing.known(at).cloned();
            let lower = CoveragePage {
                fence,
                ..page(&store, at)
            };
            let expect = store.0.borrow().current(&key).unwrap().version;
            let value = lower.encode();
            let planted = store.clone().write(&key, &Write::Exact { expect, value });
            assert!(matches!(planted, Outcome::Committed(_)), "{planted:?}");
            store.0.borrow_mut().limit = limit;
            let trace = Recorder::new(&store);
            let mut lane = Client::open(trace.clone(), MemLog::default()).unwrap();
            let covered = (key_on(at, record().pages, 0), interval(5, 9));
            assert_eq!(
                fencing.cover_page(&mut lane, &[covered]),
                Err(Withdraw::Store(StoreError::Regression(Regression::Value(
                    key
                )))),
                "{row}: the re-read of the stored page"
            );
            assert!(
                matches!(
                    trace.take()[..],
                    [Request::Write(written, Write::Exact { .. }), Request::Read(read)]
                        if [written, read] == [key; 2]
                ),
                "{row}: the store received the coverage write and then its re-read alone"
            );
            assert_eq!(fencing.known(at), known.as_ref(), "{row}");
            assert!(
                fencing.coverage().is_none(),
                "{row}: the regression latches"
            );
            assert_eq!(page(&store, at), lower, "{row}: no page is written");
        }
    }
}
