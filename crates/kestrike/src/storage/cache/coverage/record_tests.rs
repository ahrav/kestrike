//! A fencing by the shard's fence record writes that record once at its start and no page, and acknowledges a
//! coverage write only behind a read of the record that shows its session, so a deposed tenure acknowledges no
//! entry that a successor's coverage lacks.

use std::cell::RefCell;
use std::rc::Rc;

use super::super::super::store::sim::{Arm, MemLog, Point, Recorder, Request, Shared, hooked};
use super::super::super::store::{Client, Key, Write};
use super::super::super::store_tests::{page, record, seeded, shard};
use super::{Entry, FenceRefused, Fencing, Interval, Progress, Withdraw, decode_entries, page_of};
use crate::failover::records::CoveragePage;
use crate::storage::{CacheVersion, Session, session_at};

const INTERVALS: usize = 4;
const ROUNDS: usize = 2;

fn earlier() -> Session {
    session_at(3, 0)
}

fn later() -> Session {
    session_at(3, 1)
}

/// The store of [`seeded`] with the shard's fence record beside its pages, under no session.
fn recorded() -> Shared {
    let store = seeded();
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    client
        .create(Fencing::fence_record(&record()), CoveragePage::default())
        .unwrap();
    store
}

/// The interval `low..=high` of a key of page `page`; two values of `salt` give two keys.
fn entry(page: u16, salt: u8, low: u64, high: u64) -> Entry {
    let mut key = [salt; 32];
    key[..8].copy_from_slice(&u64::from(page).to_le_bytes());
    assert_eq!(page_of(&key, record().pages), page);
    (
        key,
        Interval::new(CacheVersion(low), CacheVersion(high)).unwrap(),
    )
}

/// A tenure that fenced the shard by its fence record, with its client.
type Tenure = (Client<Shared, MemLog>, Fencing);

/// The tenure of `session`, started by [`Fencing::fenced_by_record`].
fn started(store: &Shared, session: &Session) -> Tenure {
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let fenced = Fencing::fenced_by_record(&mut client, &record(), session, INTERVALS, ROUNDS);
    (client, fenced.unwrap())
}

fn commits(store: &Shared, at: u16) -> usize {
    store.0.borrow().commit_count(&Key::Page(shard(), at))
}

fn covers(fencing: &Fencing, (key, interval): Entry) -> bool {
    fencing.coverage().is_some_and(|coverage| {
        (interval.low().0..=interval.high().0).all(|v| coverage.covers(&key, CacheVersion(v)))
    })
}

/// The start's requests are the record's read, its write, each page's read and the record's read again, in that
/// order, and the coverage holds what an earlier tenure acknowledged. A start that wrote a page, that read a page
/// ahead of its write of the record, or that adopted the pages with no read of the record behind them sends other
/// requests.
#[test]
fn a_start_by_the_fence_record_writes_the_record_alone_and_reads_it_around_the_pages() {
    let store = recorded();
    let (mut opening, mut fencing) = started(&store, &earlier());
    let acknowledged = entry(0, 0x41, 5, 9);
    assert_eq!(
        fencing.cover_page(&mut opening, &[acknowledged]),
        Ok(Progress::Done)
    );
    let before = [commits(&store, 0), commits(&store, 1)];
    let trace = Recorder::new(&store);
    let mut client = Client::open(trace.clone(), MemLog::default()).unwrap();
    let successor =
        Fencing::fenced_by_record(&mut client, &record(), &later(), INTERVALS, ROUNDS).unwrap();
    let key = Fencing::fence_record(&record());
    let pages = [Key::Page(shard(), 0), Key::Page(shard(), 1)];
    let requests = trace.take();
    assert!(
        matches!(
            requests[..],
            [
                Request::Read(read),
                Request::Write(written, Write::Exact { .. }),
                Request::Read(first),
                Request::Read(second),
                Request::Read(shown),
            ] if [read, written, shown] == [key; 3] && [first, second] == pages
        ),
        "{requests:?}"
    );
    assert_eq!(
        [commits(&store, 0), commits(&store, 1)],
        before,
        "the start writes no page"
    );
    assert!(successor.complete());
    assert!(covers(&successor, acknowledged));
    assert_eq!(
        page(&store, 0).fence,
        earlier().get(),
        "a page keeps the fence of the tenure that wrote it last"
    );
}

/// A successor's whole start runs inside a deposed tenure's page write, ahead of the store's commit of it, so the
/// write commits behind the successor's read of the page. The deposed tenure's read of the record then shows the
/// successor's session and it acknowledges nothing. A tenure that acknowledged on the page write alone, or that
/// read the record ahead of the page write, would acknowledge an entry the successor's coverage lacks. The
/// successor's next write of the page fails its condition, takes the committed page as its basis and commits both
/// entries.
#[test]
fn a_page_write_that_commits_behind_a_successor_s_page_reads_is_not_acknowledged() {
    let store = recorded();
    let (_, mut deposed) = started(&store, &earlier());
    let late = entry(0, 0x41, 5, 9);
    let slot: Rc<RefCell<Option<Tenure>>> = Rc::default();
    let (inner, filled) = (store.clone(), Rc::clone(&slot));
    let hook = hooked(
        &store,
        Key::Page(shard(), 0),
        Point::BeforeWrite,
        move || {
            *filled.borrow_mut() = Some(started(&inner, &later()));
        },
    );
    let mut lane = Client::open(hook, MemLog::default()).unwrap();
    let deposing = Withdraw::NewerFence {
        page: record().pages.get(),
        fence: later().get(),
    };
    assert_eq!(deposed.cover_page(&mut lane, &[late]), Err(deposing));
    assert_eq!(
        decode_entries(&page(&store, 0).entries).unwrap(),
        [late],
        "the deposed tenure's page write committed"
    );
    let (mut client, mut successor) = slot.take().expect("the successor started");
    assert!(
        !covers(&successor, late),
        "the successor read the page ahead of the write"
    );
    let own = entry(0, 0x42, 20, 21);
    assert_eq!(
        successor.cover_page(&mut client, &[own]),
        Ok(Progress::Unresolved),
        "the successor's write fails its condition and its re-read becomes the basis"
    );
    assert!(covers(&successor, late));
    assert_eq!(
        successor.cover_page(&mut client, &[own]),
        Ok(Progress::Done)
    );
    let stored = page(&store, 0);
    assert_eq!(stored.fence, later().get());
    assert_eq!(decode_entries(&stored.entries).unwrap(), [late, own]);
}

/// The record's read behind a committed page write returns no value: the step ends unresolved, the entry is not
/// acknowledged, and the repeat of the step writes the page again, reads the record behind that write and
/// acknowledges. A tenure that acknowledged where the record read failed would end the first step `Done`.
#[test]
fn a_record_read_that_returns_no_value_leaves_the_write_unacknowledged_until_its_repeat() {
    let store = recorded();
    let (mut client, mut fencing) = started(&store, &earlier());
    let covered = entry(0, 0x41, 5, 9);
    store.schedule(Arm::Pass);
    store.schedule(Arm::Unavailable);
    assert_eq!(
        fencing.cover_page(&mut client, &[covered]),
        Ok(Progress::Unresolved)
    );
    assert_eq!(
        decode_entries(&page(&store, 0).entries).unwrap(),
        [covered],
        "the page write committed"
    );
    assert!(!fencing.acknowledged_blocks(covered));
    let before = commits(&store, 0);
    assert_eq!(
        fencing.cover_page(&mut client, &[covered]),
        Ok(Progress::Done)
    );
    assert_eq!(commits(&store, 0), before + 1);
    assert!(fencing.acknowledged_blocks(covered));
    assert_eq!(decode_entries(&page(&store, 0).entries).unwrap(), [covered]);
}

/// A shard with no fence record refuses the fencing by the record's page number, with no request on a page.
#[test]
fn a_shard_that_holds_no_fence_record_refuses_the_fencing_ahead_of_its_pages() {
    let store = seeded();
    let asked = |store: &Shared| {
        let store = store.0.borrow();
        [0, 1].map(|at| store.requests(&Key::Page(shard(), at)))
    };
    let before = asked(&store);
    let mut client = Client::open(store.clone(), MemLog::default()).unwrap();
    let refused = Fencing::fenced_by_record(&mut client, &record(), &earlier(), INTERVALS, ROUNDS);
    let page = record().pages.get();
    assert_eq!(
        refused.err(),
        Some(FenceRefused::Fence(Withdraw::NoPage { page }))
    );
    assert_eq!(asked(&store), before);
}

/// A start that reads a later session in the fence record withdraws on that read: it writes nothing and reads no
/// page.
#[test]
fn a_start_under_a_record_that_a_later_session_holds_withdraws_on_the_record_s_read() {
    let store = recorded();
    let _successor = started(&store, &later());
    let trace = Recorder::new(&store);
    let mut client = Client::open(trace.clone(), MemLog::default()).unwrap();
    let refused = Fencing::fenced_by_record(&mut client, &record(), &earlier(), INTERVALS, ROUNDS);
    let deposing = Withdraw::NewerFence {
        page: record().pages.get(),
        fence: later().get(),
    };
    assert_eq!(refused.err(), Some(FenceRefused::Fence(deposing)));
    let key = Fencing::fence_record(&record());
    let requests = trace.take();
    assert!(
        matches!(requests[..], [Request::Read(read)] if read == key),
        "{requests:?}"
    );
}

/// An earlier tenure's INVALIDATE runs inside a successor's start, at each request of that start in turn. Ahead of
/// the successor's write of the record the earlier tenure acknowledges, and the successor's page reads, which
/// follow that write, carry the entry. Behind the write the earlier tenure reads the successor's session and
/// acknowledges nothing, whether its page write lands ahead of the successor's read of the page or behind it. A
/// start that read its pages ahead of its write of the record would lack the entry of the second row, and a
/// tenure that acknowledged with no read of the record would acknowledge in the last two rows, where the
/// successor's coverage lacks the entry.
#[test]
fn an_entry_acknowledged_inside_a_successor_s_start_is_in_the_successor_s_coverage() {
    let key = Fencing::fence_record(&record());
    let rows = [
        (key, Point::AfterRead, true),
        (key, Point::BeforeWrite, true),
        (key, Point::AfterWrite, false),
        (Key::Page(shard(), 0), Point::AfterRead, false),
        (Key::Page(shard(), 1), Point::AfterRead, false),
    ];
    for (at, point, acknowledges) in rows {
        let row = format!("{at:?} {point:?}");
        let store = recorded();
        let late = entry(0, 0x41, 5, 9);
        let tenure = Rc::new(RefCell::new(Some(started(&store, &earlier()))));
        let said: Rc<RefCell<Option<Result<Progress, Withdraw>>>> = Rc::default();
        let (taken, told) = (Rc::clone(&tenure), Rc::clone(&said));
        let hook = hooked(&store, at, point, move || {
            let (mut client, mut fencing) = taken.take().expect("the step runs once");
            *told.borrow_mut() = Some(fencing.cover_page(&mut client, &[late]));
        });
        let mut client = Client::open(hook, MemLog::default()).unwrap();
        let successor =
            Fencing::fenced_by_record(&mut client, &record(), &later(), INTERVALS, ROUNDS).unwrap();
        let said = said.take().expect("the earlier tenure's step ran");
        let deposing = Withdraw::NewerFence {
            page: record().pages.get(),
            fence: later().get(),
        };
        match acknowledges {
            true => {
                assert_eq!(said, Ok(Progress::Done), "{row}");
                assert!(covers(&successor, late), "{row}");
            }
            false => assert_eq!(said, Err(deposing), "{row}"),
        }
        assert_eq!(
            decode_entries(&page(&store, 0).entries).unwrap(),
            [late],
            "{row}: the page write committed"
        );
    }
}

/// A successor takes the record behind a start's last page read. The start's read of the record then shows the
/// successor's session, and the start adopts no page. A start that adopted its pages on its write of the record
/// alone would end fenced.
#[test]
fn a_start_that_a_successor_deposes_behind_its_page_reads_adopts_no_page() {
    let store = recorded();
    let inner = store.clone();
    let last = Key::Page(shard(), record().pages.get() - 1);
    let hook = hooked(&store, last, Point::AfterRead, move || {
        let _successor = started(&inner, &later());
    });
    let mut client = Client::open(hook, MemLog::default()).unwrap();
    let refused = Fencing::fenced_by_record(&mut client, &record(), &earlier(), INTERVALS, ROUNDS);
    let deposing = Withdraw::NewerFence {
        page: record().pages.get(),
        fence: later().get(),
    };
    assert_eq!(refused.err(), Some(FenceRefused::Fence(deposing)));
}
