use std::cell::{Cell, RefCell};
use std::collections::VecDeque;
use std::num::NonZeroU16;
use std::rc::Rc;

use super::tests::{TEST_VIEW_US, periods, records};
use super::view_tests::{Events, Listing};
use super::{Duties, Open};
use crate::failover::records::CoveragePage;
use crate::failover::report::Resume;
use crate::failover::serving::{Cause, Event, State};
use crate::host::lane::tests::bounds;
use crate::host::lane::{Lane, Plane};
use crate::host::serve::loop_tests::{ROUND_US, Stage, TestOwner, staged};
use crate::host::{Exit, HostGate, Rerun};
use crate::net::DrainStage;
use crate::net::ownership::session_of;
pub(super) use crate::storage::page_coverage::key_on;
use crate::storage::page_coverage::{
    Cover, ENTRY_LEN, Entry, Interval, PageRequest, Withdraw, decode_entries, page_len, page_of,
};
use crate::storage::store::sim::{Arm, MemLog, Shared};
use crate::storage::store::{Client, Item, Key, Outcome, Read, Refusal, Store, Unavailable, Write};
use crate::storage::store_tests::{client as store_client, page as stored, shard};
use crate::storage::test_platform::TestPlatform;
use crate::storage::{CacheVersion, WorkBudget};

/// The page requests [`Paged`] arms: a write, or a read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum On {
    PageWrite,
    PageRead,
}

/// The stage's store, logging each coverage page request as `(write, page)` and arming the next page request of a
/// kind with the arm queued for it; record views and record writes pass through unlogged and unarmed. Clones share
/// the log and the queue, so the test's handle sees the lane's requests.
#[derive(Clone)]
pub(super) struct Paged {
    inner: Shared,
    log: Rc<RefCell<Vec<(bool, u16)>>>,
    faults: Rc<RefCell<VecDeque<(On, Arm)>>>,
    rejected: Rc<Cell<Option<u16>>>,
    throttled: Rc<Cell<(u16, u32)>>,
}

impl Paged {
    /// A paged store over `inner` with an empty log and no armed fault.
    pub(super) fn over(inner: &Shared) -> Self {
        Self {
            inner: inner.clone(),
            log: Rc::default(),
            faults: Rc::default(),
            rejected: Rc::default(),
            throttled: Rc::default(),
        }
    }

    fn arm(&self, on: On) {
        let mut faults = self.faults.borrow_mut();
        if faults.front().is_some_and(|(kind, _)| *kind == on) {
            let (_, arm) = faults.pop_front().unwrap();
            self.inner.0.borrow_mut().schedule(arm);
        }
    }

    fn requests(&self) -> usize {
        self.log.borrow().len()
    }

    /// Whether each request the log holds for `page` was a write, in order.
    pub(super) fn on(&self, page: u16) -> Vec<bool> {
        let log = self.log.borrow();
        (log.iter())
            .filter(|(_, on)| *on == page)
            .map(|(write, _)| *write)
            .collect()
    }

    pub(super) fn fault(&self, on: On, arm: Arm) {
        self.faults.borrow_mut().push_back((on, arm));
    }

    fn reject(&self, page: u16) {
        self.rejected.set(Some(page));
    }

    fn throttle(&self, page: u16, times: u32) {
        self.throttled.set((page, times));
    }
}

impl Store for Paged {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if let Key::Page(_, page) = key {
            self.log.borrow_mut().push((false, *page));
            self.arm(On::PageRead);
        }
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if let Key::Page(_, page) = key {
            self.log.borrow_mut().push((true, *page));
            if self.rejected.get() == Some(*page) {
                return Outcome::NotCommitted(Refusal::Rejected);
            }
            let (throttled, left) = self.throttled.get();
            if throttled == *page && left > 0 {
                self.throttled.set((throttled, left - 1));
                return Outcome::Throttled;
            }
            self.arm(On::PageWrite);
        }
        self.inner.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

type PageDuties<'w> = Duties<'w, Paged, MemLog, TestPlatform>;

fn page_duties<'w>(stage: &Stage<'w>) -> (PageDuties<'w>, Paged) {
    page_duties_over(stage, None)
}

fn page_duties_over<'w>(stage: &Stage<'w>, plane: Option<Plane>) -> (PageDuties<'w>, Paged) {
    page_duties_at(stage, plane, periods())
}

fn page_duties_at<'w>(
    stage: &Stage<'w>,
    plane: Option<Plane>,
    periods: super::Periods,
) -> (PageDuties<'w>, Paged) {
    let store = Paged::over(&stage.store);
    let lane = Lane::inline(
        Client::open(store.clone(), MemLog::default()).unwrap(),
        stage.storage,
    );
    let duties = Duties::new(
        (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        ),
        lane,
        records(),
        plane,
        bounds(),
        periods,
    );
    (duties, store)
}

pub(super) fn exclusive<S: Store>(duties: &Duties<'_, S, MemLog, TestPlatform>) {
    assert!(
        !duties.paging || duties.lane.outstanding() == 1,
        "a page job beside another unadopted job"
    );
}

pub(super) fn entry(key: [u8; 32]) -> Entry {
    (
        key,
        Interval::new(CacheVersion(3), CacheVersion(5)).unwrap(),
    )
}

pub(super) fn hold(owner: &mut TestOwner<'_>, entry: Entry) {
    let mut budget = WorkBudget::new(1024);
    owner
        .invalidate_interval(&entry.0, entry.1, 2, &mut budget)
        .expect("a held INVALIDATE");
}

pub(super) fn refused(owner: &mut TestOwner<'_>, key: &[u8; 32]) -> bool {
    !owner.coverage_mut().unwrap().admits(key, CacheVersion(4))
}

pub(super) fn commits(store: &Shared, page: u16) -> usize {
    store.0.borrow().commit_count(&Key::Page(shard(), page))
}

/// Whether the stored value of `page` blocks every version of `entry`: saturated, or holding an interval of its key
/// that contains the entry's, both bounds inclusive. A stored page whose entries do not decode fails the test.
pub(super) fn stored_covers(store: &Shared, page: u16, (key, interval): Entry) -> bool {
    let value = stored(store, page);
    let entries = decode_entries(&value.entries).expect("the stored page's entries decode");
    value.saturated
        || (entries.iter()).any(|(held, stored)| {
            *held == key && stored.low() <= interval.low() && interval.high() <= stored.high()
        })
}

pub(super) fn pages(owner: &mut TestOwner<'_>) -> NonZeroU16 {
    owner.coverage_mut().expect("the fencing").pages()
}

/// ACK-ON-COMMIT through the lane: three INVALIDATEs on one page and one on another, and a fifth held on the first
/// page while its write is in flight. While a page job's completion is held, no page request runs, every held entry
/// stays refused for FILL (COVER-BEFORE-SUBMIT) and counted held; each entry is acknowledged only once the stored
/// page covers it after a commit later than its hold, so the fifth waits for the first page's second write.
#[test]
fn each_page_is_acknowledged_only_after_its_write_committed() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let mut held: Vec<(u16, Entry, usize)> = Vec::new();
        let mut acked: Vec<Entry> = Vec::new();
        let mut frozen = None;
        let (mut windows, mut opened_at) = (0, 0);
        let mut late = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && held.is_empty() {
                    let pages = pages(owner);
                    let (p, q) = (0, pages.get() - 1);
                    for (page, skip) in [(p, 0), (p, 1), (p, 2), (q, 0)] {
                        let entry = entry(key_on(page, pages, skip));
                        hold(owner, entry);
                        assert!(refused(owner, &entry.0), "COVER-BEFORE-SUBMIT");
                        held.push((page, entry, commits(&store, page)));
                    }
                    duties.lane.inline_mut().hold();
                }
                let exit = duties.turn(owner, now);
                exclusive(&duties);
                if held.is_empty() {
                    return exit;
                }
                let inline = duties.lane.inline_mut();
                if duties.paging
                    && inline.held() > 0
                    && frozen.is_none()
                    && probe.requests() > opened_at
                {
                    frozen = Some((now, probe.requests()));
                    (windows, opened_at) = (windows + 1, probe.requests());
                }
                if let Some((at, count)) = frozen {
                    if now < at + 20 * ROUND_US {
                        assert_eq!(
                            probe.requests(),
                            count,
                            "no page request while its completion is held"
                        );
                        assert_eq!(owner.held_invalidations(), held.len() - acked.len());
                        for (_, entry, _) in &held {
                            if !acked.contains(entry) {
                                assert!(refused(owner, &entry.0), "COVER-BEFORE-SUBMIT");
                            }
                        }
                        if late.is_none() {
                            let pages = pages(owner);
                            let entry = entry(key_on(0, pages, 3));
                            hold(owner, entry);
                            held.push((0, entry, commits(&store, 0)));
                            late = Some(entry);
                        }
                    } else {
                        while duties.lane.inline_mut().release() {}
                        frozen = None;
                    }
                } else {
                    while inline.release() {}
                }
                for entry in duties.acknowledged() {
                    assert!(!acked.contains(entry), "each entry is acknowledged once");
                    let (page, _, was) = held.iter().find(|(_, held, _)| held == entry).unwrap();
                    assert!(
                        commits(&store, *page) > *was && stored_covers(&store, *page, *entry),
                        "page {page} acknowledged before a write covering the entry committed"
                    );
                    acked.push(*entry);
                }
                if acked.len() == held.len() && late.is_some() {
                    return Some(Exit::Stopped);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(acked.len(), 5);
        assert!(
            windows >= 2,
            "each page's write waited held, {windows} windows"
        );
        let late = late.unwrap();
        let first = acked.iter().position(|entry| *entry == late).unwrap();
        assert!(
            first == 4,
            "the late entry waits for its own write: {acked:?}"
        );
    });
}

fn bump_page(store: &Shared, page: u16) {
    let mut client = store_client(store);
    let read: Read<CoveragePage> = client.read(Key::Page(shard(), page)).unwrap();
    let same = read.value().clone();
    client.replace(&read, same).unwrap();
}

/// A size rejection of page 0's merged write re-reads the page and writes it saturated: the saturation refuses a
/// FILL of another key of the page before the saturated write is submitted, a key of another page stays admitted,
/// and the entry is acknowledged only after the saturated write committed. Page `B - 1`, whose version moved under
/// the tenure's basis, fails its condition, is re-read and written again without a view-period wait, and its entry
/// is acknowledged only after that write committed.
#[test]
fn a_size_rejection_saturates_and_a_failed_condition_rereads_before_any_acknowledgment() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let mut phase = 0;
        let mut pending: Option<(u16, Entry, usize)> = None;
        let mut saturating = false;
        let mut reread_at = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let pages = pages(owner);
                let (probe_key, other) = (key_on(0, pages, 1), key_on(pages.get() - 1, pages, 1));
                if duties.open == Open::Opened && pending.is_none() {
                    let page = if phase == 0 { 0 } else { pages.get() - 1 };
                    let entry = entry(key_on(page, pages, 0));
                    if phase == 0 {
                        let current = store.0.borrow().current(&Key::Page(shard(), page)).cloned();
                        store.0.borrow_mut().limit = current.unwrap().value.len() + 8;
                        assert!(!refused(owner, &probe_key), "admitted before the rejection");
                    } else {
                        store.0.borrow_mut().limit = usize::MAX;
                        bump_page(&store, page);
                    }
                    pending = Some((page, entry, commits(&store, page)));
                    hold(owner, entry);
                }
                let exit = duties.turn(owner, now);
                let Some((page, entry, was)) = pending else {
                    return exit;
                };
                if phase == 0 && probe.on(0) == [true, false] && !duties.paging {
                    assert!(
                        !duties.page_next.is_empty(),
                        "the saturated write waits a turn"
                    );
                    assert!(
                        refused(owner, &probe_key),
                        "the saturation precedes its write"
                    );
                    assert!(!refused(owner, &other), "another page stays admitted");
                    saturating = true;
                }
                if phase == 1 && probe.on(page) == [true, false] && reread_at.is_none() {
                    reread_at = Some(now);
                }
                if duties.acknowledged().contains(&entry) {
                    assert!(commits(&store, page) > was, "acknowledged after a commit");
                    assert!(stored_covers(&store, page, entry));
                    assert_eq!(probe.on(page), [true, false, true], "write, re-read, write");
                    match phase {
                        0 => {
                            assert!(saturating, "the pre-submit window was reached");
                            assert!(stored(&store, page).saturated);
                            store.0.borrow_mut().limit = usize::MAX;
                            (phase, pending) = (1, None);
                        }
                        _ => {
                            let waited = now - reread_at.unwrap();
                            assert!(waited < 10 * ROUND_US, "no view-period wait: {waited}");
                            return Some(Exit::Stopped);
                        }
                    }
                } else {
                    assert_eq!(owner.held_invalidations(), 1, "held until a commit");
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(phase, 1);
    });
}

/// Serves a tenure whose page 0 the store replaces with one fenced at `fence(own)`, above the tenure's session, with
/// one INVALIDATE held on it. The turn that adopts the page's re-read returns `exit`, the incarnation's exit, with
/// the held entry dropped unacknowledged and the authority withdrawn on the planted fence.
fn a_newer_fence_ends_the_tenure(fence: impl Fn(u64) -> u64, exit: &Exit) {
    staged(|mut stage| {
        let (mut duties, _) = page_duties(&stage);
        let store = stage.store.clone();
        let (mut held, mut observed) = (false, false);
        let mut planted = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && !held {
                    let pages = pages(owner);
                    let mut client = store_client(&store);
                    let read: Read<CoveragePage> = client.read(Key::Page(shard(), 0)).unwrap();
                    planted = fence(read.value().fence);
                    let newer = CoveragePage {
                        fence: planted,
                        ..read.value().clone()
                    };
                    client.replace(&read, newer).unwrap();
                    hold(owner, entry(key_on(0, pages, 0)));
                    assert_eq!(owner.held_invalidations(), 1);
                    held = true;
                }
                let turn = duties.turn(owner, now);
                assert!(duties.acknowledged().is_empty(), "nothing is acknowledged");
                if let Some(turn) = &turn {
                    assert_eq!(turn, exit, "the turn names the incarnation's exit");
                    assert_eq!(owner.held_invalidations(), 0, "the held entry drops");
                    assert_eq!(
                        owner.authority_report().withdrawal,
                        Some(Cause::NewerFence {
                            page: 0,
                            fence: planted
                        })
                    );
                    observed = true;
                }
                turn
            },
        );
        assert!(observed, "the turn returned the exit");
        assert_eq!(&served.exit, exit);
        assert!(served.teardown.is_ok());
    });
}

/// A page fenced by a later activated session withdraws the tenure on the page's re-read: the held entry drops
/// unacknowledged, the authority withdraws on the newer fence, and the turn returns `Deposed` before teardown.
#[test]
fn a_newer_fence_on_the_page_withdraws_and_drops_the_held_entries() {
    a_newer_fence_ends_the_tenure(|own| own + (1 << 33), &Exit::Deposed);
}

/// A page fence above the tenure's session that is no activated session shows no later tenure, here generation
/// `u32::MAX`, which `Session::activate` refuses: the turn returns `Rerun(Withdrawn)`, the exit the authority names.
#[test]
fn a_newer_fence_of_no_activated_session_reruns() {
    a_newer_fence_ends_the_tenure(
        |own| session_of(u32::MAX, own as u32),
        &Exit::Rerun(Rerun::Withdrawn),
    );
}

/// When the re-read that observes a newer page fence of generation `u32::MAX` lands after a `Cause::Unheld`
/// withdrawal, the tenure reruns with `Exit::Rerun(Rerun::Withdrawn)`, `Cause::Unheld` stays its withdrawal, and
/// `has_successor` stays false.
#[test]
fn a_newer_fence_of_no_activated_session_after_a_withdrawal_reruns() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let (mut planted, mut armed, mut withdrew) = (false, false, false);
        let mut ended = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && !planted {
                    let mut client = store_client(&store);
                    let read: Read<CoveragePage> = client.read(Key::Page(shard(), 0)).unwrap();
                    let newer = CoveragePage {
                        fence: session_of(u32::MAX, read.value().fence as u32),
                        ..read.value().clone()
                    };
                    client.replace(&read, newer).unwrap();
                    let pages = pages(owner);
                    hold(owner, entry(key_on(0, pages, 0)));
                    planted = true;
                }
                // The lane holds the re-read's completion, and the authority withdraws before it lands.
                if armed && !withdrew && duties.lane.inline_mut().held() > 0 {
                    owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                    duties.lane.inline_mut().release_all();
                    withdrew = true;
                }
                let exit = duties.turn(owner, now);
                if planted && !armed && !duties.page_next.is_empty() {
                    duties.lane.inline_mut().hold();
                    armed = true;
                } else if armed && !withdrew && probe.on(0).len() < 2 {
                    while duties.lane.inline_mut().release() {}
                }
                if exit.is_some() {
                    ended = Some((owner.has_successor(), owner.authority_report().withdrawal));
                }
                exit
            },
        );
        assert!(withdrew, "the re-read landed after the withdrawal");
        assert_eq!(probe.on(0), [true, false], "write, re-read");
        assert_eq!(ended, Some((false, Some(Cause::Unheld))));
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
    });
}

/// An unknown outcome of a write that committed acknowledges nothing and holds every page job one view period from
/// its completion. The retry fails its condition on the committed write, the re-read answers, and the write after it
/// goes out on a later turn with no second wait; the entry is acknowledged only after that write committed.
#[test]
fn an_unknown_outcome_waits_one_view_period_and_acknowledges_only_a_later_commit() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let mut pending: Option<Entry> = None;
        let mut issued: Vec<u64> = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && pending.is_none() {
                    let entry = entry(key_on(0, pages(owner), 0));
                    probe.fault(On::PageWrite, Arm::Timeout { commit: true });
                    hold(owner, entry);
                    pending = Some(entry);
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                let Some(entry) = pending else {
                    return exit;
                };
                issued.extend((before..probe.requests()).map(|_| now));
                if duties.acknowledged().contains(&entry) {
                    assert_eq!(probe.on(0), [true, true, false, true]);
                    assert!(stored_covers(&store, 0, entry));
                    return Some(Exit::Stopped);
                }
                assert!(duties.acknowledged().is_empty());
                assert_eq!(owner.held_invalidations(), 1, "held until a later commit");
                assert!(refused(owner, &entry.0));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let [unknown, retry, reread, rewrite] = issued[..] else {
            panic!("four page requests: {issued:?}");
        };
        assert!(
            retry - unknown >= TEST_VIEW_US,
            "the retry waits a view period"
        );
        assert!(
            retry - unknown <= TEST_VIEW_US + 5 * ROUND_US,
            "and resumes"
        );
        assert!(
            rewrite - reread < 5 * ROUND_US,
            "an answered re-read adds no wait"
        );
    });
}

const THROTTLE_VIEW_US: u64 = 64_000;
const THROTTLE_WAIT_US: u64 = 2_000;

fn throttle_periods() -> super::Periods {
    use crate::storage::gate_fixture::{bounds_of, limits};
    let (view, deadlines) = (THROTTLE_VIEW_US, (16_000, 6_400));
    super::Periods::new(&bounds_of(limits()), view, 60 * view, deadlines).unwrap()
}

/// The owner keeps an INVALIDATE held when the store throttles its page write and commits it. The owner issues the
/// retry between THROTTLE_WAIT_US and THROTTLE_WAIT_US + 10 * ROUND_US after issuing the throttled write. The
/// retry uses the version known before that write. It fails its condition, the re-read returns the committed
/// page, and the owner acknowledges the entry after the write that follows the re-read commits.
#[test]
fn a_throttled_write_that_committed_is_retried_on_its_kept_basis_and_acknowledged_after_a_later_commit()
 {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let store = stage.store.clone();
        let mut pending: Option<(Entry, usize)> = None;
        let mut issued: Vec<u64> = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && pending.is_none() {
                    let entry = entry(key_on(0, pages(owner), 0));
                    probe.fault(On::PageWrite, Arm::Throttled { commit: true });
                    hold(owner, entry);
                    pending = Some((entry, commits(&store, 0)));
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                let Some((entry, was)) = pending else {
                    return exit;
                };
                issued.extend((before..probe.requests()).map(|_| now));
                if duties.acknowledged().contains(&entry) {
                    assert_eq!(probe.on(0), [true, true, false, true]);
                    assert_eq!(
                        commits(&store, 0),
                        was + 2,
                        "the throttled write and the last"
                    );
                    assert!(stored_covers(&store, 0, entry));
                    return Some(Exit::Stopped);
                }
                assert!(duties.acknowledged().is_empty());
                assert_eq!(owner.held_invalidations(), 1, "held until a later commit");
                assert!(refused(owner, &entry.0));
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let [throttled, retry, reread, rewrite] = issued[..] else {
            panic!("four page requests: {issued:?}");
        };
        assert!(
            retry - throttled >= THROTTLE_WAIT_US,
            "the retry waits a thirty-second of the view period"
        );
        assert!(
            retry - throttled <= THROTTLE_WAIT_US + 10 * ROUND_US,
            "and no longer"
        );
        assert!(
            rewrite - reread < 5 * ROUND_US,
            "an answered re-read adds no wait"
        );
    });
}

/// The store throttles ten writes of page 0 in a row and commits each write of the last page. The owner issues each
/// write of page 0 between THROTTLE_WAIT_US and THROTTLE_WAIT_US + 10 * ROUND_US after the one before, one in a
/// turn. All eleven page 0 requests are writes. Between successive writes of page 0, the owner acknowledges at
/// least one entry of the last page. The owner acknowledges page 0's entry after the page's eleventh write commits.
#[test]
fn a_page_throttled_ten_times_in_a_row_waits_alone_while_another_page_is_acknowledged() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let store = stage.store.clone();
        let mut slow: Option<(Entry, usize)> = None;
        let mut other: Option<Entry> = None;
        let mut next = 0;
        let mut zero: Vec<u64> = Vec::new();
        let mut between: Vec<usize> = vec![0];
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let pages = pages(owner);
                let last = pages.get() - 1;
                if slow.is_none() {
                    let held = entry(key_on(0, pages, 0));
                    probe.throttle(0, 10);
                    hold(owner, held);
                    slow = Some((held, commits(&store, 0)));
                }
                if other.is_none() {
                    let held = entry(key_on(last, pages, next));
                    next += 1;
                    hold(owner, held);
                    other = Some(held);
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                exclusive(&duties);
                let sent = probe.log.borrow()[before..].to_vec();
                let zeros = sent.iter().filter(|(_, page)| *page == 0).count();
                assert!(zeros <= 1, "one request of page 0 in a turn");
                if zeros == 1 {
                    zero.push(now);
                    between.push(0);
                }
                let (slow_entry, was) = slow.expect("held above");
                for acknowledged in duties.acknowledged() {
                    if Some(*acknowledged) == other {
                        assert!(stored_covers(&store, last, *acknowledged));
                        *between.last_mut().expect("one count") += 1;
                        other = None;
                        continue;
                    }
                    assert_eq!(*acknowledged, slow_entry);
                    assert_eq!(probe.on(0), [true; 11], "eleven writes of page 0");
                    assert_eq!(commits(&store, 0), was + 1, "the eleventh write");
                    assert!(stored_covers(&store, 0, slow_entry));
                    return Some(Exit::Stopped);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(zero.len(), 11, "{zero:?}");
        for pair in zero.windows(2) {
            let gap = pair[1] - pair[0];
            let bounds = THROTTLE_WAIT_US..=THROTTLE_WAIT_US + 10 * ROUND_US;
            assert!(bounds.contains(&gap), "{zero:?}");
        }
        assert!(between[1..11].iter().all(|&acks| acks >= 1), "{between:?}");
    });
}

#[test]
fn an_idle_turn_behind_a_throttled_page_sorts_the_held_pairs_again_only_once_a_hold_ends_or_a_pair_is_held()
 {
    use crate::net::owner_drain_tests::COVER_SCANS;
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let (mut step, mut idle, mut sorts) = (0, 0, 0);
        let (mut throttled_at, mut adopted_at) = (0, 0);
        let mut slow: Option<Entry> = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let pages = pages(owner);
                let last = pages.get() - 1;
                match step {
                    0 => {
                        probe.throttle(0, 1);
                        slow = Some(entry(key_on(0, pages, 0)));
                        hold(owner, slow.expect("set above"));
                        hold(owner, entry(key_on(last, pages, 0)));
                    }
                    // The test holds a second pair for the last page before adoption of the job covering both pages.
                    1 => hold(owner, entry(key_on(last, pages, 1))),
                    5 => hold(owner, entry(key_on(last, pages, 2))),
                    _ => {}
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                let sent = probe.log.borrow()[before..].to_vec();
                let wrote = |page: u16| sent.contains(&(true, page));
                match step {
                    0 => {
                        assert!(wrote(0) && wrote(last), "one job of both pages: {sent:?}");
                        (step, throttled_at) = (1, now);
                    }
                    1 | 2 if !duties.acknowledged().is_empty() => {
                        assert_eq!(owner.held_invalidations(), 2, "page 0's and the later one");
                        (step, adopted_at) = (3, now);
                    }
                    1 => step = 2,
                    3 if wrote(last) => {
                        assert!(
                            now <= adopted_at + 3 * ROUND_US,
                            "the pair of the page that does not wait is written at once"
                        );
                        assert!(!wrote(0), "page 0 waits out its hold");
                    }
                    3 if !duties.acknowledged().is_empty() => {
                        assert_eq!(owner.held_invalidations(), 1, "page 0's pair alone");
                        (step, sorts) = (4, COVER_SCANS.get());
                    }
                    4 => {
                        idle += 1;
                        assert!(sent.is_empty(), "an idle turn: {sent:?}");
                        let scans = COVER_SCANS.get() - sorts;
                        assert_eq!(
                            duties.page_quiet,
                            (scans == 2).then_some(1),
                            "the scan from the lowest page records the held count"
                        );
                        if idle == 8 {
                            assert_eq!(
                                COVER_SCANS.get() - sorts,
                                2,
                                "eight idle turns sort the held pairs twice: once above the last \
                                 page written and once from the lowest page"
                            );
                            step = 5;
                        }
                    }
                    5 => {
                        assert!(now < throttled_at + THROTTLE_WAIT_US, "inside the hold");
                        assert!(
                            wrote(last),
                            "a pair held in the hold is written in its turn"
                        );
                        assert!(!wrote(0), "page 0 waits out its hold");
                        step = 6;
                    }
                    6 if wrote(0) => {
                        let bounds = THROTTLE_WAIT_US..=THROTTLE_WAIT_US + 10 * ROUND_US;
                        assert!(bounds.contains(&(now - throttled_at)), "{now}");
                        step = 7;
                    }
                    7 if duties.acknowledged().contains(&slow.expect("held")) => {
                        return Some(Exit::Stopped);
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!((served.exit, step), (Exit::Stopped, 7));
    });
}

/// A mutation drain and resume can leave the next turn with the same held-pair count but a different target page.
#[test]
fn a_pair_held_behind_a_drain_and_a_resume_inside_a_throttle_hold_is_written_on_the_next_turn() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let (mut step, mut throttled_at) = (0, 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let pages = pages(owner);
                let last = pages.get() - 1;
                match step {
                    0 => {
                        probe.throttle(0, 1);
                        hold(owner, entry(key_on(0, pages, 0)));
                        hold(owner, entry(key_on(last, pages, 0)));
                    }
                    2 => {
                        owner.drain(DrainStage::Mutations, now);
                        assert!(owner.resume(Resume::Cut), "the resume reopens admission");
                        assert_eq!(owner.held_invalidations(), 0);
                    }
                    3 => hold(owner, entry(key_on(last, pages, 1))),
                    _ => {}
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                let sent = probe.log.borrow()[before..].to_vec();
                let wrote = |page: u16| sent.contains(&(true, page));
                match step {
                    0 => {
                        assert!(wrote(0) && wrote(last), "one job of both pages: {sent:?}");
                        (step, throttled_at) = (1, now);
                    }
                    1 if duties.page_quiet == Some(1) => step = 2,
                    2 => step = 3,
                    3 => {
                        assert!(now < throttled_at + THROTTLE_WAIT_US, "inside the hold");
                        assert_eq!(owner.held_invalidations(), 1);
                        assert!(wrote(last), "the last page's write, this turn: {sent:?}");
                        return Some(Exit::Stopped);
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!((served.exit, step), (Exit::Stopped, 3));
    });
}

fn throttled_without_end(lowest: bool, after: usize) {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let store = stage.store.clone();
        let bound = THROTTLE_VIEW_US + 10 * ROUND_US;
        let mut slow: Option<(Entry, usize)> = None;
        let mut other: Option<(Entry, u64, usize)> = None;
        let mut acknowledged: Option<u64> = None;
        let mut writes = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let pages = pages(owner);
                let last = pages.get() - 1;
                let (stuck, free) = if lowest { (0, last) } else { (last, 0) };
                if slow.is_none() {
                    let held = entry(key_on(stuck, pages, 0));
                    probe.throttle(stuck, u32::MAX);
                    hold(owner, held);
                    slow = Some((held, commits(&store, stuck)));
                }
                if writes == after && other.is_none() {
                    let held = entry(key_on(free, pages, 0));
                    hold(owner, held);
                    other = Some((held, now, commits(&store, free)));
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                exclusive(&duties);
                let sent = probe.log.borrow()[before..].to_vec();
                let written = sent.iter().filter(|(_, page)| *page == stuck).count();
                writes += written;
                let (slow_entry, was) = slow.expect("held above");
                assert_eq!(commits(&store, stuck), was, "page {stuck} commits");
                assert!(!duties.acknowledged().contains(&slow_entry));
                let Some((held, at, before)) = other else {
                    assert!(duties.acknowledged().is_empty());
                    return exit;
                };
                if let Some(at) = acknowledged {
                    assert!(now <= at + bound, "no further write of page {stuck}");
                    return (written > 0).then_some(Exit::Stopped).or(exit);
                }
                if duties.acknowledged().contains(&held) {
                    assert!(commits(&store, free) > before && stored_covers(&store, free, held));
                    assert_eq!(owner.held_invalidations(), 1, "page {stuck}'s entry");
                    acknowledged = Some(now);
                    return exit;
                }
                assert_eq!(written, 0, "page {stuck} is written ahead of page {free}");
                assert!(now <= at + bound, "page {free}'s entry waits");
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(writes > after, "{writes} writes of the throttled page");
    });
}

#[test]
fn a_page_throttled_without_end_leaves_the_next_page_job_to_an_entry_of_another_page() {
    throttled_without_end(true, 3);
    throttled_without_end(false, 3);
    throttled_without_end(false, 1);
}

/// One page job carries a throttled write of page 0 and a write of the last page whose outcome is unknown. The
/// owner issues its next page request between THROTTLE_VIEW_US and THROTTLE_VIEW_US + 10 * ROUND_US after that
/// job, and that request is the only page request of its turn.
#[test]
fn an_unknown_outcome_beside_a_throttled_write_holds_every_page_for_a_view_period() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let mut held = false;
        let mut issued: Vec<(u64, u16)> = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && !held {
                    let pages = pages(owner);
                    probe.fault(On::PageWrite, Arm::Throttled { commit: false });
                    probe.fault(On::PageWrite, Arm::Timeout { commit: false });
                    for page in [0, pages.get() - 1] {
                        hold(owner, entry(key_on(page, pages, 0)));
                    }
                    held = true;
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                let sent = probe.log.borrow()[before..].to_vec();
                issued.extend(sent.iter().map(|&(_, page)| (now, page)));
                if issued.len() >= 4 {
                    return Some(Exit::Stopped);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let [(first, 0), (second, _), (third, _), (fourth, _)] = issued[..] else {
            panic!("both pages' writes, then one request a turn: {issued:?}");
        };
        assert_eq!(first, second, "both writes leave in one turn");
        let bounds = THROTTLE_VIEW_US..=THROTTLE_VIEW_US + 10 * ROUND_US;
        assert!(bounds.contains(&(third - second)), "{issued:?}");
        assert!(fourth > third, "one request in the turn behind the hold");
    });
}

/// One page job carries a write of page 0 that commits and whose outcome is unknown, and a write of the last page
/// that commits. The owner keeps writing the last page inside page 0's hold and acknowledges those entries. Page
/// 0's next request is a read, between THROTTLE_WAIT_US and THROTTLE_WAIT_US + 10 * ROUND_US after the job, and
/// the write on the read value follows within five rounds. The owner acknowledges page 0's entry only after that
/// write commits: the page then holds two commits more than before the job.
fn unknown_beside_a_commit() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties_at(&stage, None, throttle_periods());
        let store = stage.store.clone();
        let mut lost: Option<(Entry, usize)> = None;
        let mut other: Option<Entry> = None;
        let mut next = 0;
        let mut issued: Vec<(u64, bool, u16)> = Vec::new();
        let mut acknowledged_at: Option<usize> = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let pages = pages(owner);
                let last = pages.get() - 1;
                if lost.is_none() {
                    let held = entry(key_on(0, pages, 0));
                    probe.fault(On::PageWrite, Arm::Timeout { commit: true });
                    hold(owner, held);
                    lost = Some((held, commits(&store, 0)));
                }
                if other.is_none() {
                    let held = entry(key_on(last, pages, next));
                    next += 1;
                    hold(owner, held);
                    other = Some(held);
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                let sent = probe.log.borrow()[before..].to_vec();
                issued.extend(sent.iter().map(|&(write, page)| (now, write, page)));
                let (lost_entry, was) = lost.expect("held above");
                for acknowledged in duties.acknowledged() {
                    if Some(*acknowledged) == other {
                        other = None;
                    } else if *acknowledged == lost_entry {
                        acknowledged_at = Some(commits(&store, 0) - was);
                        return Some(Exit::Stopped);
                    }
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(
            acknowledged_at,
            Some(2),
            "page 0's entry is acknowledged by the commit behind the read alone"
        );
        let [(job, true, 0), (beside, true, last), ..] = issued[..] else {
            panic!("both pages' writes first: {issued:?}");
        };
        assert_eq!(job, beside, "both writes leave in one turn");
        let zero: Vec<(u64, bool)> = (issued.iter())
            .filter(|(_, _, page)| *page == 0)
            .map(|&(at, write, _)| (at, write))
            .collect();
        let again = zero.get(1).map_or(u64::MAX, |&(at, _)| at);
        let inside = (issued.iter())
            .filter(|&&(at, write, page)| write && page == last && at > job && at < again)
            .count();
        assert!(
            inside >= 1,
            "the last page is written inside page 0's hold: {issued:?}"
        );
        let bounds = THROTTLE_WAIT_US..=THROTTLE_WAIT_US + 10 * ROUND_US;
        assert!(
            bounds.contains(&(again - job)),
            "page 0 is asked again a thirty-second of the view period behind the job: {issued:?}"
        );
        assert_eq!(
            probe.on(0),
            [true, false, true],
            "the unknown write, the read, the write on the read value"
        );
        assert!(
            zero[2].0 - again < 5 * ROUND_US,
            "an answered read adds no wait"
        );
    });
}

#[test]
fn an_unknown_outcome_beside_a_commit_holds_its_own_page_alone_and_the_page_is_read_before_its_next_write()
 {
    unknown_beside_a_commit();
}

/// Control: with `ACK_ON_UNKNOWN` planted, the fencing answers page 0's unknown outcome as a commit, and the scene
/// fails at its assertion on the acknowledgment.
#[test]
#[should_panic(expected = "page 0's entry is acknowledged by the commit behind the read alone")]
fn a_planted_acknowledgment_of_an_unknown_outcome_fails_the_scene_at_its_acknowledgment() {
    crate::storage::page_coverage::ACK_ON_UNKNOWN.with(|plant| plant.set(true));
    unknown_beside_a_commit();
}

/// A withdrawal or a close that lands while a page write is in flight: the committed write is adopted as the page's
/// known value, nothing is acknowledged, and every held entry, the one on another page included, drops at once.
#[test]
fn an_authority_change_during_a_page_write_acknowledges_nothing() {
    for event in [Event::Withdraw(Cause::Unheld), Event::Close] {
        staged(|mut stage| {
            let (mut duties, probe) = page_duties(&stage);
            let store = stage.store.clone();
            let (mut held, mut changed, mut adopted) = (false, false, false);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if duties.open == Open::Opened && !held {
                        let pages = pages(owner);
                        hold(owner, entry(key_on(0, pages, 0)));
                        hold(owner, entry(key_on(pages.get() - 1, pages, 0)));
                        duties.lane.inline_mut().hold();
                        held = true;
                    }
                    let exit = duties.turn(owner, now);
                    if !held {
                        return exit;
                    }
                    if duties.paging && !changed {
                        owner.authority_event(event, now);
                        changed = true;
                    } else if changed && !duties.paging && !adopted {
                        assert!(duties.acknowledged().is_empty(), "{event:?}");
                        assert_eq!(owner.held_invalidations(), 0, "{event:?}");
                        let current = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
                        let known = owner.coverage_mut().unwrap().known(0).map(Read::version);
                        assert_eq!(known, current.map(|item| item.version), "{event:?}");
                        adopted = true;
                    } else if adopted {
                        assert_eq!(probe.on(0), [true], "{event:?}: no later page request");
                        return Some(Exit::Stopped);
                    }
                    if changed {
                        while duties.lane.inline_mut().release() {}
                    }
                    exit
                },
            );
            match event {
                // A closed authority ends the tenure at the turn of the close, ahead of the duty's adoption.
                Event::Close => {
                    assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
                    assert!(duties.acknowledged().is_empty());
                    assert_eq!(probe.on(0), [true], "no later page request");
                }
                _ => {
                    assert!(adopted, "{event:?}");
                    assert_eq!(served.exit, Exit::Stopped);
                }
            }
        });
    }
}

/// A withdrawal after a size rejection's re-read, while the saturated write waits for its turn, drops the write:
/// no further page request reaches the store and nothing is acknowledged.
#[test]
fn a_withdrawal_drops_a_waiting_follow_up_request() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let (mut held, mut withdrawn_at) = (false, None);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && !held {
                    let current = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
                    store.0.borrow_mut().limit = current.unwrap().value.len() + 8;
                    let entry = entry(key_on(0, pages(owner), 0));
                    hold(owner, entry);
                    held = true;
                }
                let exit = duties.turn(owner, now);
                assert!(duties.acknowledged().is_empty());
                if held
                    && withdrawn_at.is_none()
                    && !duties.page_next.is_empty()
                    && probe.on(0).len() == 2
                {
                    owner.authority_event(Event::Withdraw(Cause::Unheld), now);
                    withdrawn_at = Some(now);
                }
                if let Some(at) = withdrawn_at {
                    assert_eq!(probe.on(0), [true, false], "the saturated write is dropped");
                    if now > at + 30 * ROUND_US {
                        assert!(duties.page_next.is_empty());
                        return Some(Exit::Stopped);
                    }
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(withdrawn_at.is_some());
    });
}

/// Store capacity returns before the next `duties.turn`. Draining mutations and resuming with `Resume::Cut` in that
/// interval discards the pending saturated write. An owner that stays open issues it.
#[test]
fn a_drain_and_a_resume_drop_a_waiting_follow_up_request() {
    for drained in [true, false] {
        staged(|mut stage| {
            let (mut duties, probe) = page_duties(&stage);
            let store = stage.store.clone();
            let (mut held, mut waiting_at) = (false, None);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if duties.open == Open::Opened && !held {
                        let current = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
                        store.0.borrow_mut().limit = current.unwrap().value.len() + 8;
                        let entry = entry(key_on(0, pages(owner), 0));
                        hold(owner, entry);
                        held = true;
                    }
                    let exit = duties.turn(owner, now);
                    if held
                        && waiting_at.is_none()
                        && !duties.page_next.is_empty()
                        && probe.on(0).len() == 2
                    {
                        store.0.borrow_mut().limit = usize::MAX;
                        if drained {
                            owner.drain(DrainStage::Mutations, now);
                            assert!(owner.resume(Resume::Cut), "the resume reopens admission");
                        }
                        waiting_at = Some((now, commits(&store, 0)));
                    }
                    let Some((at, before)) = waiting_at else {
                        return exit;
                    };
                    if !drained {
                        return (probe.on(0).len() == 3).then_some(Exit::Stopped).or(exit);
                    }
                    assert_eq!(probe.on(0), [true, false], "the saturated write is dropped");
                    assert!(duties.acknowledged().is_empty());
                    if now > at + 30 * ROUND_US {
                        assert!(duties.page_next.is_empty());
                        assert_eq!(commits(&store, 0), before, "no page commit");
                        assert!(!stored(&store, 0).saturated);
                        return Some(Exit::Stopped);
                    }
                    exit
                },
            );
            assert_eq!(served.exit, Exit::Stopped, "{drained}");
            assert!(waiting_at.is_some(), "{drained}");
            if !drained {
                assert_eq!(probe.on(0), [true, false, true], "the saturated write");
                assert!(stored(&store, 0).saturated);
            }
        });
    }
}

#[test]
fn a_newer_fence_in_a_re_read_behind_the_first_error_of_its_job_deposes_the_tenure() {
    crate::storage::store_tests::PAGES.with(|count| count.set(3));
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let (mut phase, mut planted, mut observed) = (0, 0, false);
        let mut committed = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let pages = pages(owner);
                if duties.open == Open::Opened && phase == 0 {
                    let current = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
                    store.0.borrow_mut().limit = current.unwrap().value.len() + 8;
                    probe.reject(0);
                    hold(owner, entry(key_on(0, pages, 0)));
                    hold(owner, entry(key_on(1, pages, 0)));
                    phase = 1;
                }
                if phase == 1 && duties.page_next.len() == 2 && probe.on(1) == [true] {
                    hold(owner, entry(key_on(2, pages, 0)));
                    phase = 2;
                }
                if phase == 2 && duties.page_next.len() == 3 && probe.on(2) == [true] {
                    let limit = store.0.borrow().limit;
                    store.0.borrow_mut().limit = usize::MAX;
                    let mut client = store_client(&store);
                    let read: Read<CoveragePage> = client.read(Key::Page(shard(), 2)).unwrap();
                    planted = read.value().fence + (1 << 33);
                    let newer = CoveragePage {
                        fence: planted,
                        ..read.value().clone()
                    };
                    client.replace(&read, newer).unwrap();
                    store.0.borrow_mut().limit = limit;
                    committed = commits(&store, 1);
                    phase = 3;
                }
                let exit = duties.turn(owner, now);
                assert!(duties.acknowledged().is_empty(), "nothing is acknowledged");
                if let Some(exit) = &exit {
                    assert_eq!(phase, 3, "the job of two saturated writes and the re-read");
                    assert_eq!(exit, &Exit::Deposed);
                    let cause = Cause::NewerFence {
                        page: 2,
                        fence: planted,
                    };
                    assert_eq!(owner.authority_report().withdrawal, Some(cause));
                    observed = true;
                }
                exit
            },
        );
        assert!(observed, "the turn returned the exit");
        assert_eq!(served.exit, Exit::Deposed);
        assert_eq!(probe.on(0), [true, false, true], "page 0's rejected writes");
        assert_eq!(
            probe.on(1),
            [true, false, true],
            "page 1's rejected write, its re-read and its saturated write"
        );
        assert_eq!(
            (commits(&store, 1), stored(&store, 1).saturated),
            (committed + 1, true),
            "page 1's saturated write committed at the store behind page 0's rejection"
        );
        assert_eq!(probe.on(2), [true, false], "page 2's write and its re-read");
    });
}

#[test]
fn a_loss_read_while_a_page_job_is_gathered_submits_no_request() {
    use crate::net::owner_drain_tests::{gate_reads_to_loss, lose_at_gate_read};
    for at in [2, 3] {
        staged(|mut stage| {
            let (mut duties, probe) = page_duties(&stage);
            let store = stage.store.clone();
            let (mut held, mut armed, mut gathered) = (false, false, false);
            let (_, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if duties.open == Open::Opened && !held {
                        let current = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
                        store.0.borrow_mut().limit = current.unwrap().value.len() + 8;
                        let entry = entry(key_on(0, pages(owner), 0));
                        hold(owner, entry);
                        held = true;
                    }
                    if held && !armed && !duties.page_next.is_empty() && probe.on(0).len() == 2 {
                        store.0.borrow_mut().limit = usize::MAX;
                        lose_at_gate_read(at);
                        armed = true;
                    }
                    let before = commits(&store, 0);
                    let exit = duties.turn(owner, now);
                    if armed && gate_reads_to_loss().is_none() {
                        assert_eq!(
                            probe.on(0),
                            [true, false],
                            "gate read {at}: the saturated write is dropped"
                        );
                        assert!(
                            !duties.paging && duties.page_next.is_empty(),
                            "gate read {at}"
                        );
                        assert_eq!(commits(&store, 0), before, "gate read {at}: no page commit");
                        assert!(!stored(&store, 0).saturated, "gate read {at}");
                        gathered = true;
                        return Some(Exit::Stopped);
                    }
                    exit
                },
            );
            assert!(
                gathered,
                "gate read {at}: the gate read the loss while the job was gathered"
            );
        });
    }
}

/// A store rejection of the saturated write withdraws the fencing with no authority event: the turn that adopts it
/// ends the incarnation with `Rerun::Withdrawn`, with the held entry dropped, no authority withdrawal and the
/// fencing's coverage closed, and nothing is acknowledged.
#[test]
fn a_rejected_saturated_write_ends_the_tenure() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let (mut held, mut observed) = (false, false);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && !held {
                    store.0.borrow_mut().limit = page_len(0) - 1;
                    let entry = entry(key_on(0, pages(owner), 0));
                    hold(owner, entry);
                    held = true;
                }
                let exit = duties.turn(owner, now);
                assert!(duties.acknowledged().is_empty(), "nothing is acknowledged");
                if exit.is_some() {
                    assert_eq!(owner.held_invalidations(), 0);
                    assert_eq!(owner.authority_report().withdrawal, None);
                    assert!(owner.coverage_mut().unwrap().coverage().is_none());
                    observed = true;
                }
                exit
            },
        );
        assert!(observed, "the turn returned the exit");
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        assert_eq!(
            probe.on(0),
            [true, false, true],
            "write, re-read, saturated write"
        );
    });
}

/// A store regression in a page job withdraws the authority under `Cause::Regression`, whichever reply of the job
/// precedes the regression: the saved re-read of page 0 or page 0's write of unknown outcome.
#[test]
fn a_regression_behind_another_reply_of_its_job_withdraws_the_authority_under_its_cause() {
    for reread_first in [true, false] {
        staged(|mut stage| {
            let (mut duties, probe) = page_duties(&stage);
            let store = stage.store.clone();
            let (mut phase, mut observed) = (0, false);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    let pages = pages(owner);
                    let regressing = |owner: &mut TestOwner<'_>| {
                        bump_page(&store, 1);
                        hold(owner, entry(key_on(1, pages, 0)));
                        probe.fault(On::PageWrite, Arm::DoubleWin);
                    };
                    if duties.open == Open::Opened && phase == 0 {
                        if reread_first {
                            bump_page(&store, 0);
                        } else {
                            probe.fault(On::PageWrite, Arm::Timeout { commit: false });
                        }
                        hold(owner, entry(key_on(0, pages, 0)));
                        if !reread_first {
                            regressing(owner);
                        }
                        phase = 1;
                    }
                    if reread_first && phase == 1 && !duties.page_next.is_empty() {
                        regressing(owner);
                        phase = 2;
                    }
                    let exit = duties.turn(owner, now);
                    assert!(duties.acknowledged().is_empty(), "nothing is acknowledged");
                    if exit.is_some() {
                        assert_eq!(
                            owner.authority_report().withdrawal,
                            Some(Cause::Regression),
                            "{reread_first}"
                        );
                        assert_eq!(duties.page_single, !reread_first, "{reread_first}");
                        assert!(owner.coverage_mut().unwrap().coverage().is_none());
                        observed = true;
                    }
                    exit
                },
            );
            assert!(observed, "{reread_first}: the turn returned the exit");
            assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn), "{reread_first}");
            assert_eq!(probe.on(0), [true], "{reread_first}: page 0's one write");
            assert_eq!(probe.on(1), [true], "{reread_first}: page 1's one write");
        });
    }
}

/// Two awaited re-reads come back in one page job. Page 0 reads saturated and holds an entry under the tenure's own
/// fence, which the fencing refuses as malformed, a refusal that gives the authority no cause, and the job ends at
/// that reply. Page 1 comes back behind it under the tenure's own fence at its known version, valid in form, with
/// the known page's interval and one more: the store lost the tenure's acknowledged write of that version and then
/// took another page at it, and the tenure's one store client admits the page, since its mark compares the version
/// and the fence. One version holds one value, so that reply shows a store regression, and the turn that adopts the
/// job reports it before it returns: the authority withdraws under `Cause::Regression`, the fencing still answers
/// page 0's refusal, and neither reply gives a write basis, a continuation or an acknowledgment. The status the
/// tenure publishes at its end carries the regression beside a clear watermark, and sealed as a report it fires the
/// one paging row `withdrawn-regression`.
///
/// The twin job tells which of the two replies gave that cause. Its page 0 is the same malformed page, and its page 1
/// comes back at the known version as the known page, byte for byte, so the store shows no regression. The fencing
/// answers the same refusal and the tenure ends with the same exit, which the duties name for a serving authority as
/// well, but the authority serves on with no cause and no report row fires.
#[test]
fn a_re_read_at_its_known_version_with_another_value_behind_a_malformed_one_withdraws_the_authority_as_a_regression()
 {
    for conflict in [true, false] {
        a_re_read_at_its_known_version_behind_a_malformed_one(conflict);
    }
}

/// One job of the case above. Page 1's re-read returns another value than the known page where `conflict` holds, and
/// the known page otherwise.
fn a_re_read_at_its_known_version_behind_a_malformed_one(conflict: bool) {
    use crate::failover::records::Record;
    use crate::failover::report::alarm_tests::{catalog, report_rows_firing, row, severity};
    use crate::failover::report::{RecoveryStatus, Watermark, Withdrawal};
    use crate::storage::page_coverage::encode_entries;
    // What each job leaves: the authority's state and cause, the ending entry's withdrawal, and the rows that fire.
    let (authority, withdrawal, rows): (_, _, &[_]) = if conflict {
        (
            (State::Withdrawn, Some(Cause::Regression)),
            Some(Withdrawal::Regression),
            &[("withdrawn-regression", "page", 1)],
        )
    } else {
        ((State::Serving, None), None, &[])
    };
    staged(|mut stage| {
        let (duties, probe) = page_duties(&stage);
        let mut duties = duties.linked(super::Linked {
            link: Box::leak(Box::<crate::host::link::Link>::default()),
            run: crate::host::link::tests::run(42),
            status_us: TEST_VIEW_US,
            recovery: Some(RecoveryStatus::NO_ATTEMPT),
            ended: None,
        });
        let store = stage.store.clone();
        let stored_version = |page| {
            let store = store.0.borrow();
            store.current(&Key::Page(shard(), page)).unwrap().version
        };
        let plant = |page: u16, planted: &CoveragePage| {
            let write = Write::Exact {
                expect: stored_version(page),
                value: planted.encode(),
            };
            let written = store.clone().write(&Key::Page(shard(), page), &write);
            assert!(matches!(written, Outcome::Committed(_)), "page {page}");
        };
        let (mut phase, mut observed) = (0, false);
        let mut lost = None;
        let mut known = [None, None];
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let pages = pages(owner);
                if duties.open == Open::Opened && phase == 0 {
                    probe.fault(On::PageWrite, Arm::LostWrite);
                    lost = Some(entry(key_on(1, pages, 0)));
                    hold(owner, lost.unwrap());
                    phase = 1;
                }
                if phase == 1 && duties.acknowledged() == [lost.unwrap()] && !duties.paging {
                    let fencing = owner.coverage_mut().unwrap();
                    let own = fencing.session();
                    let acknowledged = fencing.known(1).cloned().unwrap();
                    assert_eq!(
                        stored_version(1).next(),
                        Some(acknowledged.version()),
                        "premise: the store acknowledged page 1's write and holds the version below it"
                    );
                    let mut entries = vec![lost.unwrap()];
                    entries.extend(conflict.then(|| entry(key_on(1, pages, 2))));
                    let other = CoveragePage {
                        entries: encode_entries(&entries),
                        ..acknowledged.value().clone()
                    };
                    plant(1, &other);
                    assert_eq!(
                        (stored_version(1), other.fence, other.succeeds(acknowledged.value())),
                        (acknowledged.version(), own, Ok(())),
                        "premise: page 1 stands at its known version under the own fence and keeps the successor rule"
                    );
                    assert_eq!(&other != acknowledged.value(), conflict);
                    let malformed = CoveragePage {
                        fence: own,
                        saturated: true,
                        entries: encode_entries(&[entry(key_on(0, pages, 1))]),
                        ..CoveragePage::default()
                    };
                    plant(0, &malformed);
                    probe.reject(1);
                    hold(owner, entry(key_on(0, pages, 0)));
                    hold(owner, entry(key_on(1, pages, 1)));
                    let fencing = owner.coverage_mut().unwrap();
                    known = [fencing.known(0).cloned(), fencing.known(1).cloned()];
                    phase = 2;
                }
                let exit = duties.turn(owner, now);
                assert!(
                    phase < 2 || duties.acknowledged().is_empty(),
                    "behind the lost write nothing is acknowledged"
                );
                if exit.is_some() {
                    assert_eq!(phase, 2, "the job of the two re-reads");
                    let report = owner.authority_report();
                    assert_eq!(
                        (report.state, report.withdrawal),
                        authority,
                        "conflict {conflict}: the turn that adopts the job reports page 1's regression alone"
                    );
                    let fencing = owner.coverage_mut().unwrap();
                    assert_eq!(
                        fencing.cover_reread(0).err(),
                        Some(Withdraw::Malformed { page: 0 }),
                        "the fencing answers the first reply's refusal"
                    );
                    assert_eq!(
                        [fencing.known(0).cloned(), fencing.known(1).cloned()],
                        known,
                        "neither reply is a write basis"
                    );
                    assert!(duties.page_next.is_empty(), "no continuation");
                    let ending = duties.ending_status().and_then(|status| status.entry);
                    let ending = ending.expect("the ending status holds the tenure's entry");
                    assert_eq!(
                        (ending.shard.get(), ending.volume.as_str()),
                        (7, "vol-0123456789abcdef0"),
                        "the entry of the fixture's shard and volume"
                    );
                    assert_eq!(
                        (ending.withdrawal, ending.watermark),
                        (withdrawal, Watermark::Clear),
                        "the regression is the fencing's, and the client's alarm stays clear"
                    );
                    let catalog = catalog();
                    let (firing, _) = report_rows_firing(ending);
                    let fired: Vec<_> = (firing.iter())
                        .map(|(id, count)| (id.as_str(), severity(&row(&catalog, id)), *count))
                        .collect();
                    assert_eq!(fired, rows, "conflict {conflict}");
                    observed = true;
                }
                exit
            },
        );
        assert!(observed, "the turn returned the exit");
        assert_eq!(served.exit, Exit::Rerun(Rerun::Withdrawn));
        assert_eq!(
            *probe.log.borrow(),
            [(true, 1), (true, 0), (true, 1), (false, 0), (false, 1)],
            "page 1's lost write, the two refused writes of one job and their re-reads of the next, and no write behind"
        );
    });
}

/// A coverage step that fails after the authority withdrew takes the authority's exit: on a flip the adopting turn
/// itself returns `Deposed`, and under `Unheld`, which names no exit, the turn returns none and the post-withdrawal
/// view keeps running with no further page request.
#[test]
fn a_failed_page_step_takes_the_withdrawn_authoritys_exit() {
    for (cause, expected) in [(Cause::Flipped, Some(Exit::Deposed)), (Cause::Unheld, None)] {
        staged(|mut stage| {
            let (mut duties, probe) = page_duties(&stage);
            let store = stage.store.clone();
            let (mut held, mut adopted, mut views) = (false, None, 0);
            let (served, _) = stage.serve_until(
                |_, _, _| {},
                |owner, now| {
                    if duties.open == Open::Opened && !held {
                        store.0.borrow_mut().limit = page_len(0) - 1;
                        let entry = entry(key_on(0, pages(owner), 0));
                        hold(owner, entry);
                        held = true;
                    }
                    let saturated_held = duties.lane.inline_mut().held() > 0;
                    if saturated_held && adopted.is_none() {
                        duties.lane.inline_mut().release();
                        owner.authority_event(Event::Withdraw(cause), now);
                        let exit = duties.turn(owner, now);
                        assert_eq!(exit, expected, "{cause:?}");
                        adopted = Some(now);
                        return exit;
                    }
                    let viewing = duties.viewing.is_some();
                    let exit = duties.turn(owner, now);
                    if held && probe.on(0) == [true, false] && !duties.page_next.is_empty() {
                        duties.lane.inline_mut().hold();
                    }
                    if let Some(at) = adopted {
                        while duties.lane.inline_mut().release() {}
                        assert_eq!(probe.on(0), [true, false, true], "{cause:?}");
                        views += usize::from(!viewing && duties.viewing.is_some());
                        if now > at + 10 * TEST_VIEW_US {
                            return Some(Exit::Stopped);
                        }
                    }
                    exit
                },
            );
            assert!(adopted.is_some(), "{cause:?}");
            match expected {
                Some(exit) => assert_eq!(served.exit, exit),
                None => {
                    assert_eq!(served.exit, Exit::Stopped);
                    assert!(views >= 2, "the view keeps running: {views}");
                }
            }
        });
    }
}

/// After an unavailable re-read following a failed condition, the page's entry stays held and refuses FILL, and the
/// next request for either held page waits at least one view period after the re-read. Both writes share an issue
/// timestamp.
#[test]
fn an_unavailable_reread_waits_one_view_period_for_every_page() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let store = stage.store.clone();
        let mut held: Vec<(u16, Entry, usize)> = Vec::new();
        let mut issued: Vec<(u64, bool, u16)> = Vec::new();
        let mut acked: Vec<Entry> = Vec::new();
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && held.is_empty() {
                    let pages = pages(owner);
                    bump_page(&store, 0);
                    probe.fault(On::PageRead, Arm::Unavailable);
                    for page in [0, pages.get() - 1] {
                        let entry = entry(key_on(page, pages, 0));
                        hold(owner, entry);
                        held.push((page, entry, commits(&store, page)));
                    }
                }
                let before = probe.requests();
                let exit = duties.turn(owner, now);
                exclusive(&duties);
                let log = probe.log.borrow().clone();
                issued.extend(
                    log[before..]
                        .iter()
                        .map(|&(write, page)| (now, write, page)),
                );
                for entry in duties.acknowledged() {
                    let (page, _, was) = held.iter().find(|(_, held, _)| held == entry).unwrap();
                    assert!(commits(&store, *page) > *was && stored_covers(&store, *page, *entry));
                    acked.push(*entry);
                }
                if !held.is_empty() && acked.is_empty() {
                    assert_eq!(owner.held_invalidations(), 2);
                    for (_, entry, _) in &held {
                        assert!(refused(owner, &entry.0));
                    }
                }
                if !held.is_empty() && acked.len() == held.len() {
                    return Some(Exit::Stopped);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        let [
            (first, true, 0),
            (second, true, _),
            (reread, false, 0),
            (resumed, _, _),
            ..,
        ] = issued[..]
        else {
            panic!("both pages' writes, then the failed write's re-read: {issued:?}");
        };
        assert_eq!(first, second, "both writes leave in one turn");
        assert!(
            resumed - reread >= TEST_VIEW_US,
            "no page request during the wait"
        );
        assert!(
            resumed - reread <= TEST_VIEW_US + 5 * ROUND_US,
            "and resumes"
        );
    });
}

/// The owner's split halves keep one write in flight: a second `cover_begin` starts nothing, an unpaired reply
/// leaves the write in flight, and a continuation that arrives after the authority closed is dropped as
/// unresolved, with no further store request and nothing acknowledged.
#[test]
fn the_owner_drops_a_continuation_once_its_authority_closed() {
    staged(|mut stage| {
        let (mut duties, _) = page_duties(&stage);
        let store = stage.store.clone();
        let mut ran = false;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open != Open::Opened {
                    return duties.turn(owner, now);
                }
                let current = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
                store.0.borrow_mut().limit = current.unwrap().value.len() + 8;
                let entry = entry(key_on(0, pages(owner), 0));
                hold(owner, entry);
                let mut client = store_client(&store);
                let request = owner.cover_begin(None, now).unwrap().expect("a page write");
                assert!(
                    owner.cover_begin(None, now).unwrap().is_none(),
                    "one write in flight"
                );
                let stray = PageRequest::reread(shard(), 0).run(&mut client);
                let mut acknowledged = Vec::new();
                assert_eq!(
                    owner.cover_end(stray, &mut acknowledged, now).err(),
                    Some(Withdraw::Unpaired)
                );
                assert!(
                    owner.cover_begin(None, now).unwrap().is_none(),
                    "still in flight"
                );
                let rejected = request.run(&mut client);
                let committed = commits(&store, 0);
                owner.authority_event(Event::Close, now);
                let ended = owner.cover_end(rejected, &mut acknowledged, now);
                assert!(matches!(ended, Ok(Cover::Unresolved)), "{ended:?}");
                assert!(acknowledged.is_empty());
                assert_eq!(owner.held_invalidations(), 0);
                assert_eq!(commits(&store, 0), committed);
                ran = true;
                Some(Exit::Stopped)
            },
        );
        assert!(ran);
        assert_eq!(
            served.exit,
            Exit::Rerun(Rerun::Withdrawn),
            "the closed authority's exit outranks the duty's"
        );
    });
}

/// `Duties::acknowledged` names a turn's acknowledgments: an entry held again after its acknowledgment is
/// acknowledged a second time by its second write, and no turn between repeats either acknowledgment.
#[test]
fn an_entry_held_twice_is_acknowledged_once_per_write() {
    staged(|mut stage| {
        let (mut duties, _) = page_duties(&stage);
        let store = stage.store.clone();
        let mut pending: Option<(Entry, usize)> = None;
        let (mut turns, mut holds) = (0, 0);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                if duties.open == Open::Opened && pending.is_none() {
                    let entry = entry(key_on(0, pages(owner), 0));
                    hold(owner, entry);
                    holds += 1;
                    pending = Some((entry, commits(&store, 0)));
                }
                let exit = duties.turn(owner, now);
                let Some((entry, was)) = pending else {
                    return exit;
                };
                if duties.acknowledged().contains(&entry) {
                    assert!(commits(&store, 0) > was);
                    turns += 1;
                    if holds == 2 {
                        return Some(Exit::Stopped);
                    }
                    pending = None;
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(turns, 2, "one acknowledging turn per write");
    });
}

/// The page rotation restarts while the lane is idle: once the write of the last page is acknowledged and a turn
/// passed with nothing held, an entry held on the first page has its write issued by the next turn, and a turn with
/// nothing held and no write in flight issues no request.
#[test]
fn an_entry_held_after_an_idle_turn_is_written_on_the_next_turn() {
    staged(|mut stage| {
        let (mut duties, probe) = page_duties(&stage);
        let mut step = 0;
        let mut issued = 0;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let pages = pages(owner);
                let last = pages.get() - 1;
                if duties.open == Open::Opened && step == 0 {
                    hold(owner, entry(key_on(last, pages, 0)));
                    step = 1;
                }
                if step == 3 {
                    hold(owner, entry(key_on(0, pages, 0)));
                    issued = probe.requests();
                }
                let exit = duties.turn(owner, now);
                match step {
                    1 if !duties.acknowledged().is_empty() => {
                        assert_eq!(probe.on(last), [true], "the last page's write");
                        (step, issued) = (2, probe.requests());
                    }
                    2 => {
                        assert_eq!(probe.requests(), issued, "an idle turn issues nothing");
                        assert_eq!(owner.held_invalidations(), 0);
                        step = 3;
                    }
                    3 => {
                        assert_eq!(probe.on(0), [true], "the first page's write, this turn");
                        return Some(Exit::Stopped);
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(step, 3);
    });
}

#[test]
fn a_page_write_goes_out_on_the_turn_of_a_listing_and_acknowledges_beside_it() {
    const WINDOW_US: u64 = 8 * ROUND_US;
    staged(|mut stage| {
        let plane = Plane(Box::new(Listing::new(&Events::default())));
        let (mut duties, probe) = page_duties_over(&stage, Some(plane));
        let mut listing = None;
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let idle = duties.plane.is_some() && duties.lane.outstanding() == 0;
                let begins = duties.open == Open::Opened
                    && listing.is_none()
                    && idle
                    && now + 2 * WINDOW_US < duties.view_at;
                let issued = probe.requests();
                if begins {
                    let held = entry(key_on(0, pages(owner), 0));
                    hold(owner, held);
                    duties.listing_at = now;
                    duties.lane.inline_mut().hold();
                    listing = Some(now);
                }
                let exit = duties.turn(owner, now);
                exclusive(&duties);
                let Some(at) = listing else {
                    return exit;
                };
                assert!(duties.plane.is_none(), "the listing is unadopted");
                if begins {
                    assert_eq!(
                        probe.requests(),
                        issued + 1,
                        "the page's request goes out on the turn of the listing"
                    );
                }
                if now == at + WINDOW_US {
                    assert_eq!(owner.held_invalidations(), 1);
                    assert!(duties.lane.inline_mut().release());
                }
                if !duties.acknowledged().is_empty() {
                    return Some(Exit::Stopped);
                }
                assert!(now <= at + 2 * WINDOW_US, "the write is acknowledged");
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert!(listing.is_some(), "the listing and the hold shared a turn");
        assert_eq!(probe.on(0), [true], "one write of the page");
    });
}

const CALL_US: u64 = 10_000;
const SLOW_VIEW_US: u64 = 1_000_000;
const SLOW_DEADLINE_US: u64 = SLOW_VIEW_US / 10;
const PACED_PAGE_CAP: u32 = 65_536;
const WHOLE_PAGE_CAP: u32 = 409_600;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Answers {
    Each,
    NoPageWrite,
    Throttled {
        share: u64,
    },
    /// For the first `calls` page write calls, `First` forwards the first `most` page writes of a call to the inner
    /// store in request order and throttles the rest.
    First {
        most: usize,
        calls: usize,
    },
    /// `Figure` forwards a page write to the inner store when its reserve holds at least `page` units, which the
    /// write then takes, and throttles any other. The reserve gains `units` a second up to `units`.
    Figure {
        units: u64,
        page: u64,
    },
    /// `Unknown` forwards every page write to the inner store and returns an unknown outcome for `share` in
    /// 1,000 of them, drawn.
    Unknown {
        share: u64,
    },
    /// `Below` throttles writes to pages numbered below `page` and permits writes to pages numbered `page` or higher.
    Below {
        page: u16,
    },
}

#[derive(Clone, Copy)]
enum Load {
    Every {
        us: u64,
        most: u64,
    },
    InFlight(u64),
    /// `Scattered(n)` counts held and queued INVALIDATEs toward `n`. The odd multiplier permutes the `u64` arrival
    /// numbers before `numbered_on` encodes them.
    Scattered(u64),
    ByPage {
        on_page: u64,
        flying: u64,
    },
}

#[derive(Clone)]
struct Timed {
    inner: Shared,
    owed: Rc<Cell<u64>>,
    now: Rc<Cell<u64>>,
    answers: Rc<Cell<Answers>>,
    drawn: Rc<Cell<u64>>,
    /// `asked` counts page writes that `written` has processed under [`Answers::First`] in the current call.
    asked: Rc<Cell<usize>>,
    /// `reserve` holds the [`Answers::Figure`] reserve in millionths of a unit and the time of its last refill.
    reserve: Rc<Cell<(u64, u64)>>,
    throttled: Rc<Cell<u64>>,
    calls: Rc<RefCell<Vec<(u64, usize)>>>,
    units: Rc<Cell<u64>>,
}

impl Timed {
    fn charge(&self, pages: usize) {
        let dark = self.answers.get() == Answers::NoPageWrite && pages > 0;
        let call = if dark { SLOW_DEADLINE_US } else { CALL_US };
        self.owed.set(self.owed.get() + call);
        if pages > 0 {
            self.calls.borrow_mut().push((self.now.get(), pages));
        }
    }

    fn draw(&self) -> u64 {
        let mut x = self.drawn.get();
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.drawn.set(x);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d) >> 11
    }

    fn written(&mut self, key: &Key, write: &Write) -> Outcome {
        if let (Key::Page(..), Write::Create(value) | Write::Exact { value, .. }) = (key, write) {
            self.units
                .set(self.units.get() + value.len().div_ceil(1_024) as u64);
        }
        let asked = self.asked.get();
        let admitted = match (self.answers.get(), key) {
            (Answers::NoPageWrite, Key::Page(..)) => return Outcome::Unknown,
            (Answers::Throttled { share }, Key::Page(..)) => self.draw() % 1_000 >= share,
            (Answers::First { most, calls }, Key::Page(..)) => {
                self.asked.set(asked + 1);
                asked < most || self.calls.borrow().len() > calls
            }
            (Answers::Figure { units, page }, Key::Page(..)) => {
                let at = self.now.get() + self.owed.get();
                let (held, since) = self.reserve.get();
                let held = (held + units * (at - since)).min(units * 1_000_000);
                let cost = page * 1_000_000;
                let left = if cost <= held { held - cost } else { held };
                self.reserve.set((left, at));
                cost <= held
            }
            (Answers::Below { page }, Key::Page(_, on)) => *on >= page,
            (Answers::Unknown { share }, Key::Page(..)) => {
                let lost = self.draw() % 1_000 < share;
                let outcome = self.inner.write(key, write);
                return if lost { Outcome::Unknown } else { outcome };
            }
            _ => true,
        };
        if !admitted {
            self.throttled.set(self.throttled.get() + 1);
            return Outcome::Throttled;
        }
        self.inner.write(key, write)
    }
}

impl Store for Timed {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.charge(0);
        self.inner.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.charge(0);
        keys.iter().map(|key| self.inner.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.charge(usize::from(matches!(key, Key::Page(..))));
        self.asked.set(0);
        self.written(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let pages = writes.iter().filter_map(|(key, _)| match key {
            Key::Page(_, page) => Some(*page),
            _ => None,
        });
        let mut pages: Vec<u16> = pages.collect();
        self.charge(pages.len());
        let sent = pages.len();
        pages.sort_unstable();
        pages.dedup();
        assert_eq!(pages.len(), sent, "one request of a page in a call");
        self.asked.set(0);
        let written = writes.iter().map(|(key, write)| self.written(key, write));
        written.collect()
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

fn numbered(n: u64) -> Entry {
    let mut key = [0x5a; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    entry(key)
}

/// [`numbered`] with the four bytes behind the number counted up until the key lies on page `n % pages`: arrivals in
/// a row take pages in a row, and a permuted number takes the page of its remainder. `key_on` counts its keys from 0
/// and gives no key for a number it did not count, so it cannot give a permuted number's key. The count stops at
/// 2^20, a thousand times the keys a page of 1,024 asks on average, so a page function that never gives the page
/// fails the case and does not hold it.
fn numbered_on(n: u64, pages: NonZeroU16) -> Entry {
    let page = (n % u64::from(pages.get())) as u16;
    let mut key = numbered(n).0;
    let found = (0_u32..1 << 20).any(|salt| {
        key[8..12].copy_from_slice(&salt.to_le_bytes());
        page_of(&key, pages) == page
    });
    assert!(found, "a key of page {page}");
    entry(key)
}

struct Paced {
    waits: Vec<u64>,
    arrivals: u64,
    calls: Vec<(u64, usize)>,
    throttled: u64,
    opened: u64,
    units: u64,
    walked: usize,
}

fn paced(pages: u16, answers: Answers, load: Load, run_us: u64) -> Paced {
    paced_on(PACED_PAGE_CAP, pages, answers, load, run_us)
}

fn paced_on(page_cap: u32, pages: u16, answers: Answers, load: Load, run_us: u64) -> Paced {
    use crate::host::serve::loop_tests::ROUND_CAP;
    use crate::net::owner_drain_tests::ROWS_ENDED;
    use crate::storage::gate_fixture::{bounds_of, limits};
    use crate::storage::store_tests::{PAGE_CAP, PAGES};
    PAGES.with(|count| count.set(pages));
    PAGE_CAP.with(|cap| cap.set(page_cap));
    ROUND_CAP.with(|cap| cap.set((run_us + 5_000_000) / ROUND_US));
    let periods = super::Periods::new(
        &bounds_of(limits()),
        SLOW_VIEW_US,
        60 * SLOW_VIEW_US,
        (SLOW_VIEW_US / 4, SLOW_DEADLINE_US),
    )
    .unwrap();
    staged(|mut stage| {
        let store = Timed {
            inner: stage.store.clone(),
            owed: Rc::default(),
            now: Rc::default(),
            answers: Rc::new(Cell::new(Answers::Each)),
            drawn: Rc::new(Cell::new(0x9e37_79b9_7f4a_7c15)),
            asked: Rc::default(),
            reserve: Rc::default(),
            throttled: Rc::default(),
            calls: Rc::default(),
            units: Rc::default(),
        };
        let lane = Lane::inline(
            Client::open(store.clone(), MemLog::default()).unwrap(),
            stage.storage,
        );
        let gates = (
            &HostGate::qualified(),
            crate::failover::reconcile::StandbyGate::qualified(),
        );
        let mut duties = Duties::new(gates, lane, records(), None, bounds(), periods);
        duties.lane.inline_mut().hold();
        let shared = stage.store.clone();
        let count = NonZeroU16::new(pages).expect("a page count");
        let mut due: VecDeque<u64> = VecDeque::new();
        let (mut busy_until, mut opened, mut arrivals) = (0, None, 0);
        let mut backlog: VecDeque<(Entry, u64)> = VecDeque::new();
        let mut held: Vec<(Entry, u64)> = Vec::new();
        let mut waits = Vec::new();
        let mut walked = 0;
        let named = match load {
            Load::Every { most, .. } => most,
            Load::ByPage { on_page, .. } => on_page * u64::from(pages),
            Load::InFlight(_) | Load::Scattered(_) => u64::MAX,
        };
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                while due.front().is_some_and(|at| *at <= now) {
                    due.pop_front();
                    duties.lane.inline_mut().release();
                }
                if duties.open == Open::Opened && opened.is_none() {
                    opened = Some(now);
                    store.answers.set(answers);
                }
                if let Some(from) = opened {
                    let wanted = |arrivals: u64, waiting: usize| match load {
                        Load::Every { us, .. } => arrivals * us <= now - from,
                        Load::InFlight(flying)
                        | Load::Scattered(flying)
                        | Load::ByPage { flying, .. } => (waiting as u64) < flying,
                    };
                    while arrivals < named && wanted(arrivals, held.len() + backlog.len()) {
                        let key = match load {
                            Load::Scattered(_) => arrivals.wrapping_mul(0x9e37_79b9_7f4a_7c15),
                            Load::ByPage { on_page, .. } => {
                                arrivals % on_page * u64::from(pages) + arrivals / on_page
                            }
                            _ => arrivals,
                        };
                        backlog.push_back((numbered_on(key, count), now));
                        arrivals += 1;
                    }
                }
                while let Some(&(entry, at)) = backlog.front() {
                    let mut budget = WorkBudget::new(1024);
                    if (owner.invalidate_interval(&entry.0, entry.1, 2, &mut budget)).is_err() {
                        break;
                    }
                    held.push((entry, at));
                    backlog.pop_front();
                }
                let before = duties.lane.inline_mut().held();
                store.owed.set(0);
                store.now.set(now);
                ROWS_ENDED.set(0);
                let exit = duties.turn(owner, now);
                walked = walked.max(ROWS_ENDED.get());
                let after = duties.lane.inline_mut().held();
                if after > before {
                    busy_until = busy_until.max(now) + store.owed.get();
                    due.extend((before..after).map(|_| busy_until));
                }
                for entry in duties.acknowledged() {
                    let at = held.iter().position(|(held, _)| held == entry).unwrap();
                    waits.push(now - held.swap_remove(at).1);
                    let page = page_of(&entry.0, count);
                    assert!(!stored(&shared, page).saturated, "page {page} is saturated");
                    assert!(stored_covers(&shared, page, *entry), "page {page}");
                }
                let ended = opened.is_some_and(|from| now >= from + run_us);
                let settled = arrivals == named && backlog.is_empty() && held.is_empty();
                if ended || settled {
                    return Some(Exit::Stopped);
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        Paced {
            waits,
            arrivals,
            calls: store.calls.borrow().clone(),
            throttled: store.throttled.get(),
            opened: opened.expect("the tenure opened"),
            units: store.units.get(),
            walked,
        }
    })
}

#[test]
fn a_hundred_invalidates_a_second_over_64_pages_wait_under_100_ms_at_the_median_at_a_store_of_10_ms()
 {
    let every = Load::Every {
        us: 10_000,
        most: 3_000,
    };
    let mut paced = paced(64, Answers::Each, every, 40_000_000);
    assert_eq!(paced.arrivals, 3_000);
    assert_eq!(paced.waits.len(), 3_000, "every INVALIDATE is acknowledged");
    paced.waits.sort_unstable();
    let median = paced.waits[paced.waits.len() / 2];
    assert!(
        median < 100_000,
        "the median wait is {median} us, and the largest {} us",
        paced.waits[paced.waits.len() - 1]
    );
}

#[test]
fn a_store_that_answers_no_page_write_takes_sixteen_requests_and_then_one_a_view_period() {
    let at_once = Load::Every { us: 0, most: 64 };
    let paced = paced(64, Answers::NoPageWrite, at_once, 5_000_000);
    assert!(
        paced.waits.is_empty(),
        "an unknown write acknowledges nothing"
    );
    let sizes: Vec<usize> = paced.calls.iter().map(|&(_, pages)| pages).collect();
    assert_eq!(sizes, [16, 1, 1, 1, 1], "the page writes of five seconds");
    let times: Vec<u64> = paced.calls.iter().map(|&(at, _)| at).collect();
    assert!(times[0] < paced.opened + 10 * ROUND_US, "{times:?}");
    for pair in times.windows(2) {
        assert!(pair[1] - pair[0] >= SLOW_VIEW_US, "{times:?}");
    }
}

#[test]
fn a_store_that_throttles_every_page_write_takes_sixteen_requests_five_at_doubling_holds_and_then_one_a_view_period()
 {
    throttled_whole(64);
}

#[test]
fn a_purge_of_4096_pairs_at_a_store_that_throttles_every_page_write_keeps_its_window_and_its_holds()
{
    throttled_whole(crate::net::INVALIDATIONS as u64);
}

fn throttled_whole(pairs: u64) {
    let at_once = Load::Every { us: 0, most: pairs };
    let paced = paced(64, Answers::Throttled { share: 1_000 }, at_once, 5_000_000);
    assert!(paced.waits.is_empty(), "{:?}", paced.waits);
    let sizes: Vec<usize> = paced.calls.iter().map(|&(_, pages)| pages).collect();
    assert_eq!(sizes, [16, 1, 1, 1, 1, 1, 1, 1, 1], "five seconds");
    let times: Vec<u64> = paced.calls.iter().map(|&(at, _)| at).collect();
    assert!(times[0] < paced.opened + 10 * ROUND_US, "{times:?}");
    let holds = [31_250, 62_500, 125_000, 250_000, 500_000];
    let holds = holds.into_iter().chain(std::iter::repeat(SLOW_VIEW_US));
    for (pair, hold) in times.windows(2).zip(holds) {
        let gap = pair[1] - pair[0];
        let bounds = CALL_US + hold..=CALL_US + hold + 10 * ROUND_US;
        assert!(bounds.contains(&gap), "{gap} us for {hold} us: {times:?}");
    }
}

#[test]
fn one_page_write_in_a_hundred_throttled_leaves_a_thousand_acknowledged_invalidates_a_second() {
    let _memory = crate::host::plan::tests::holding_mib(670);
    let run_us = 30_000_000;
    let paced = paced(
        64,
        Answers::Throttled { share: 10 },
        Load::InFlight(16),
        run_us,
    );
    let acknowledged = paced.waits.len() as u64;
    assert!(
        acknowledged >= 1_000 * run_us / 1_000_000,
        "{acknowledged} acknowledged in 30 s over {} page write calls",
        paced.calls.len()
    );
}

#[test]
fn a_hundred_invalidates_a_second_with_one_page_write_in_ten_throttled_wait_under_100_ms_at_the_median()
 {
    let every = Load::Every {
        us: 10_000,
        most: 3_000,
    };
    let mut paced = paced(64, Answers::Throttled { share: 100 }, every, 40_000_000);
    assert_eq!(paced.arrivals, 3_000);
    assert_eq!(paced.waits.len(), 3_000, "every INVALIDATE is acknowledged");
    paced.waits.sort_unstable();
    let median = paced.waits[paced.waits.len() / 2];
    assert!(
        median < 100_000,
        "the median wait is {median} us, and the largest {} us",
        paced.waits[paced.waits.len() - 1]
    );
}

#[test]
fn a_hundred_invalidates_a_second_with_one_page_write_in_a_hundred_of_unknown_outcome_wait_under_100_ms_at_the_median()
 {
    let every = Load::Every {
        us: 10_000,
        most: 3_000,
    };
    let mut paced = paced(64, Answers::Unknown { share: 10 }, every, 40_000_000);
    assert_eq!(paced.arrivals, 3_000);
    assert_eq!(paced.waits.len(), 3_000, "every INVALIDATE is acknowledged");
    paced.waits.sort_unstable();
    let median = paced.waits[paced.waits.len() / 2];
    assert!(
        median < 100_000,
        "the median wait is {median} us, and the largest {} us",
        paced.waits[paced.waits.len() - 1]
    );
}

#[test]
fn sixty_four_invalidates_in_flight_over_1024_pages_keep_1400_a_second_at_one_page_write_in_a_hundred_throttled_and_1200_at_one_in_ten()
 {
    let run_us = 30_000_000;
    let rows = [(10, 1_400), (100, 1_200)];
    crate::storage::warm_sim::on_case_threads(rows.len(), |at| {
        let (share, floor) = rows[at];
        let throttled = Answers::Throttled { share };
        let paced = paced(1024, throttled, Load::Scattered(64), run_us);
        let acknowledged = paced.waits.len() as u64;
        assert!(
            acknowledged >= floor * run_us / 1_000_000,
            "{acknowledged} acknowledged in 30 s with {share} page writes in 1,000 throttled"
        );
    });
}

#[test]
fn two_pages_throttled_without_end_leave_1000_acknowledged_invalidates_a_second_of_64_in_flight_over_1024_pages()
 {
    let run_us = 10_000_000;
    let below = Answers::Below { page: 2 };
    let paced = paced(1024, below, Load::Scattered(64), run_us);
    let acknowledged = paced.waits.len() as u64;
    assert!(paced.throttled >= 100, "{} throttled", paced.throttled);
    assert!(
        acknowledged >= 1_000 * run_us / 1_000_000,
        "{acknowledged} acknowledged in 10 s over {} page write calls",
        paced.calls.len()
    );
}

#[test]
fn four_and_eight_pages_throttled_without_end_leave_11000_and_7000_acknowledged_invalidates_in_10_s_of_64_in_flight_over_1024_pages()
 {
    for (page, floor) in [(4, 11_000), (8, 7_000)] {
        let below = Answers::Below { page };
        let paced = paced(1024, below, Load::Scattered(64), 10_000_000);
        let acknowledged = paced.waits.len();
        assert!(paced.throttled >= 100, "{} throttled", paced.throttled);
        assert!(
            acknowledged >= floor,
            "{acknowledged} acknowledged in 10 s with {page} pages throttled, over {} page write calls",
            paced.calls.len()
        );
    }
}

#[test]
fn a_table_of_40000_write_units_throttles_under_200_page_writes_of_400_kb_a_second() {
    let seconds = 10;
    let figure = Answers::Figure {
        units: 40_000,
        page: 400,
    };
    let paced = paced(1024, figure, Load::Scattered(64), seconds * 1_000_000);
    let sent: u64 = paced.calls.iter().map(|&(_, pages)| pages as u64).sum();
    let committed = sent - paced.throttled;
    assert!(
        paced.throttled < 200 * seconds,
        "the store throttled {} page writes of {sent} in {seconds} s",
        paced.throttled
    );
    assert!(
        committed >= 90 * seconds,
        "{committed} page writes committed in {seconds} s of the 100 a second the table admits"
    );
}

fn offered(answers: Answers, a_second: u64, seconds: u64) -> (Paced, u64) {
    let every = Load::Every {
        us: 1_000_000 / a_second,
        most: u64::MAX,
    };
    let mut paced = paced(430, answers, every, seconds * 1_000_000);
    paced.waits.sort_unstable();
    let sent: u64 = paced.calls.iter().map(|&(_, pages)| pages as u64).sum();
    let committed = sent - paced.throttled;
    (paced, committed)
}

#[test]
fn an_owner_offered_89_invalidates_a_second_on_a_table_of_1429_write_units_commits_more_entries_a_page_write_than_the_mean_page_of_a_full_held_list_holds()
 {
    let figure = Answers::Figure {
        units: 1_429,
        page: 301,
    };
    let (paced, committed) = offered(figure, 89, 240);
    let acknowledged = paced.waits.len() as u64;
    let admitted = 1_429 * (240 + 1) / 301;
    assert_eq!(admitted, 1_144);
    assert!(
        (admitted - 8..=admitted).contains(&committed),
        "{committed} page writes committed"
    );
    assert!(
        acknowledged * 430 > committed * crate::net::INVALIDATIONS as u64,
        "{acknowledged} acknowledged of {} over {committed} page writes",
        paced.arrivals
    );
}

#[test]
fn three_hundred_invalidates_a_second_over_430_pages_with_one_page_write_in_a_hundred_throttled_wait_under_100_ms_at_the_99th()
 {
    let (paced, _) = offered(Answers::Throttled { share: 10 }, 300, 30);
    let acknowledged = paced.waits.len();
    assert_eq!(paced.arrivals, 9_001);
    assert!(paced.throttled >= 50, "{} throttled", paced.throttled);
    assert!(acknowledged >= 8_990, "{acknowledged} acknowledged");
    let at_99th = paced.waits[acknowledged * 99 / 100];
    assert!(at_99th < 100_000, "{at_99th} us at the 99th");
}

#[test]
fn one_page_throttled_without_end_leaves_the_invalidates_of_the_other_429_pages_acknowledged() {
    let (paced, _) = offered(Answers::Below { page: 1 }, 15, 60);
    let pages = NonZeroU16::new(430).unwrap();
    let on_page_0 = (0..paced.arrivals)
        .filter(|&arrival| page_of(&numbered_on(arrival, pages).0, pages) == 0)
        .count();
    let acknowledged = paced.waits.len();
    assert_eq!(paced.arrivals, 901);
    assert!(paced.throttled >= 100, "{} throttled", paced.throttled);
    assert!(
        acknowledged + on_page_0 + 2 >= 901,
        "{acknowledged} acknowledged, {on_page_0} on page 0"
    );
}

#[test]
fn a_store_that_commits_one_page_write_a_call_takes_sixteen_requests_and_then_one_or_two_a_call() {
    let at_once = Load::Every { us: 0, most: 64 };
    let first = Answers::First {
        most: 1,
        calls: usize::MAX,
    };
    let paced = paced(64, first, at_once, 5_000_000);
    assert_eq!(paced.waits.len(), 64, "every INVALIDATE is acknowledged");
    let sizes: Vec<usize> = paced.calls.iter().map(|&(_, pages)| pages).collect();
    assert_eq!(sizes[..7], [16, 1, 2, 1, 2, 1, 2], "{sizes:?}");
    assert!(sizes.iter().skip(1).all(|&pages| pages <= 2), "{sizes:?}");
}

#[test]
fn four_page_jobs_with_no_throttled_reply_bring_a_job_of_one_request_back_to_sixteen() {
    let at_once = Load::Every { us: 0, most: 64 };
    let first = Answers::First { most: 1, calls: 5 };
    let paced = paced(1024, first, at_once, 5_000_000);
    assert_eq!(paced.waits.len(), 64, "every INVALIDATE is acknowledged");
    let sizes: Vec<usize> = paced.calls.iter().map(|&(_, pages)| pages).collect();
    assert_eq!(sizes[..10], [16, 1, 2, 1, 2, 1, 2, 4, 8, 16], "{sizes:?}");
}

#[test]
fn a_hundred_invalidates_a_second_over_1024_pages_with_one_page_write_in_ten_throttled_wait_under_a_second()
 {
    let every = Load::Every {
        us: 10_000,
        most: 3_000,
    };
    let mut paced = paced(1024, Answers::Throttled { share: 100 }, every, 40_000_000);
    assert_eq!(paced.arrivals, 3_000);
    assert_eq!(paced.waits.len(), 3_000, "every INVALIDATE is acknowledged");
    paced.waits.sort_unstable();
    let longest = paced.waits[paced.waits.len() - 1];
    assert!(
        longest < 1_000_000,
        "the longest wait is {longest} us, and the median {} us",
        paced.waits[paced.waits.len() / 2]
    );
}

#[test]
fn a_purge_sent_page_by_page_writes_at_most_ten_times_what_its_entries_take_once() {
    let on_page = 4_153;
    let flying = crate::net::INVALIDATIONS as u64;
    let paced = paced_on(
        WHOLE_PAGE_CAP,
        8,
        Answers::Each,
        Load::ByPage { on_page, flying },
        60_000_000,
    );
    assert_eq!(
        paced.waits.len() as u64,
        8 * on_page,
        "each is acknowledged"
    );
    let once = (8 * on_page * ENTRY_LEN as u64).div_ceil(1_024);
    assert_eq!(once, 1_558);
    assert!(
        paced.units <= 10 * once,
        "the purge of {} keys wrote {} write units, {} times the {once} that its entries take written once",
        paced.waits.len(),
        paced.units,
        paced.units / once
    );
}

#[test]
fn no_turn_reads_more_than_256_held_rows_behind_its_page_writes() {
    let walked = [1, 430].map(|pages| {
        let at_once = Load::Every {
            us: 0,
            most: crate::net::INVALIDATIONS as u64,
        };
        let paced = paced_on(WHOLE_PAGE_CAP, pages, Answers::Each, at_once, 10_000_000);
        assert_eq!(paced.waits.len(), 4_096, "each is acknowledged");
        paced.walked
    });
    assert!(
        walked.iter().all(|&rows| rows <= 256),
        "the held rows the longest turn read, with 4,096 held on one page and on 430: {walked:?}"
    );
}

fn answered_to_one_peer(pairs: u64) -> (usize, u64, usize) {
    use crate::host::serve::loop_tests::ROUND_CAP;
    use crate::net::SessionState;
    use crate::net::owner_drain_tests::ROWS_ENDED;
    use crate::storage::store_tests::{PAGE_CAP, PAGES};
    PAGES.with(|count| count.set(16));
    PAGE_CAP.with(|cap| cap.set(PACED_PAGE_CAP));
    ROUND_CAP.with(|cap| cap.set(20_000));
    staged(|mut stage| {
        let (mut duties, _) = page_duties(&stage);
        duties.page_at = u64::MAX;
        let (mut sent, mut answered) = (0_u64, 0_usize);
        let (dropped, walked) = (Cell::new(0), Cell::new(0));
        let (mut jobs, settled) = (0, Cell::new(None::<u64>));
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let mut client = rounds.client.borrow_mut();
                if client.state() != SessionState::Active {
                    return;
                }
                while client.take_invalidated().is_some() {
                    answered += 1;
                }
                for _ in 0..4 {
                    if sent < pairs && client.invalidate(numbered(sent).0, 3, 5).is_ok() {
                        sent += 1;
                    }
                }
                if settled.get().is_some_and(|at| turn > at + 200 + pairs) {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            },
            |owner, now| {
                if owner.held_invalidations() as u64 == pairs && duties.page_at == u64::MAX {
                    duties.page_at = 0;
                }
                let before = duties.paging;
                let exit = duties.turn(owner, now);
                jobs += usize::from(!before && duties.paging);
                walked.set(walked.get().max(ROWS_ENDED.replace(0)));
                dropped.set(owner.serve_report().dropped_replies);
                if jobs > 0 && owner.held_invalidations() == 0 && settled.get().is_none() {
                    settled.set(Some(now / ROUND_US));
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(jobs, 1, "one page job carries the sixteen pages");
        (answered, dropped.get(), walked.get())
    })
}

#[test]
fn sixteen_pages_that_acknowledge_64_pairs_of_one_peer_in_one_turn_answer_every_pair() {
    use crate::net::owner_drain_tests::{Plant, with_plant};
    assert_eq!(crate::net::owner_tests::OWNER.serve.replies, 8);
    assert_eq!(answered_to_one_peer(64), (64, 0, 64));
    let unkept = with_plant(Plant::RefusedAnswerDropped, || answered_to_one_peer(64));
    assert_eq!(unkept.0, 8, "the answers a ring of 8 takes in the turn");
}

/// The 8-slot reply ring limits how many answers it holds at once; the owner still answers all 256 pairs acknowledged in one turn.
#[test]
fn sixteen_pages_that_acknowledge_256_pairs_of_one_peer_in_one_turn_answer_every_pair() {
    assert_eq!(crate::net::owner_tests::OWNER.serve.replies, 8);
    assert_eq!(answered_to_one_peer(256), (256, 0, 256));
}
#[test]
fn sixteen_pages_that_commit_4096_pairs_of_one_peer_answer_every_pair_at_256_a_turn() {
    assert_eq!(crate::net::owner_tests::OWNER.serve.replies, 8);
    let (answered, dropped, walked) = answered_to_one_peer(crate::net::INVALIDATIONS as u64);
    assert_eq!((answered, dropped), (4_096, 0));
    assert!((256..=256 + 8 + 1).contains(&walked), "{walked} rows");
}

/// One peer purges `pairs` entries of one page and sends the last entry's INVALIDATE a second time before the page
/// write. Returns the owner's rows ended in the turn that adopts the write and in the turn after it, the lane's
/// outstanding jobs ahead of that second turn, the INVALIDATED answers the client took, the place of the repeat's
/// answer among them, and whether an answer carried the first request of the repeated entry.
fn answered_behind_a_repeat(pairs: u64) -> ([usize; 2], usize, usize, Option<usize>, bool) {
    use crate::host::serve::loop_tests::ROUND_CAP;
    use crate::net::SessionState;
    use crate::net::owner_drain_tests::ROWS_ENDED;
    use crate::storage::store_tests::{PAGE_CAP, PAGES};
    PAGES.with(|count| count.set(1));
    PAGE_CAP.with(|cap| cap.set(WHOLE_PAGE_CAP));
    ROUND_CAP.with(|cap| cap.set(20_000));
    staged(|mut stage| {
        let (mut duties, _) = page_duties(&stage);
        duties.page_at = u64::MAX;
        let (mut sent, mut answered) = (0_u64, 0_usize);
        let (mut first, mut repeat) = (None::<u64>, None::<u64>);
        let (mut place, mut stale) = (None::<usize>, false);
        let resent = Cell::new(None::<u64>);
        let (mut jobs, settled) = (0, Cell::new(None::<u64>));
        let (mut rows, mut idle) = ([0_usize; 2], usize::MAX);
        let (served, _) = stage.serve_until(
            |rounds, turn, stop| {
                let mut client = rounds.client.borrow_mut();
                if client.state() != SessionState::Active {
                    return;
                }
                while let Some(done) = client.take_invalidated() {
                    if Some(done.request) == repeat {
                        place = Some(answered);
                    }
                    stale |= Some(done.request) == first;
                    answered += 1;
                }
                for _ in 0..4 {
                    if sent < pairs
                        && let Ok(request) = client.invalidate(numbered(sent).0, 3, 5)
                    {
                        sent += 1;
                        first = Some(request);
                    }
                }
                if sent == pairs
                    && repeat.is_none()
                    && let Ok(request) = client.invalidate(numbered(pairs - 1).0, 3, 5)
                {
                    repeat = Some(request);
                    resent.set(Some(turn));
                }
                if settled.get().is_some_and(|at| turn > at + 200 + pairs) {
                    stop.store(true, std::sync::atomic::Ordering::Release);
                }
            },
            |owner, now| {
                let held = owner.held_invalidations() as u64 == pairs;
                let joined = resent.get().is_some_and(|at| now / ROUND_US > at + 16);
                if held && joined && duties.page_at == u64::MAX {
                    duties.page_at = 0;
                }
                let outstanding = duties.lane().outstanding();
                let before = duties.paging;
                let exit = duties.turn(owner, now);
                jobs += usize::from(!before && duties.paging);
                let ended = ROWS_ENDED.replace(0);
                match settled.get() {
                    None if jobs > 0 && owner.held_invalidations() == 0 => {
                        settled.set(Some(now / ROUND_US));
                        rows[0] = ended;
                    }
                    Some(at) if now / ROUND_US == at + 1 => {
                        rows[1] = ended;
                        idle = outstanding;
                    }
                    _ => {}
                }
                exit
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
        assert_eq!(jobs, 1, "one page job carries the page");
        (rows, idle, answered, place, stale)
    })
}

#[test]
fn a_repeat_joined_to_a_purge_of_512_pairs_is_answered_in_the_idle_turn_behind_the_turn_that_adopts_the_page_write()
 {
    let (rows, idle, answered, place, stale) = answered_behind_a_repeat(512);
    assert!(
        rows[0] >= 256,
        "premise: the adopting turn ends 256 rows: {rows:?}"
    );
    assert_eq!(
        idle, 0,
        "premise: no job is outstanding ahead of the next turn"
    );
    assert!(
        rows[1] >= 256,
        "the turn behind the adopting turn ends the rows its bound left, with no completion to adopt: {rows:?}"
    );
    assert_eq!(answered, 512, "each pair is answered once");
    assert_eq!(
        place,
        Some(511),
        "the repeat's answer is the last, behind the bound"
    );
    assert!(
        !stale,
        "the repeated entry is answered under its later request alone"
    );
}
