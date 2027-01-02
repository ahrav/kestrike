//! The walk of a page job around the shard's last page: [`Duties::cover`] begins above the page its predecessor
//! ended on, goes on from the first page while the job has room, and keeps the request limit of a job, the hold of
//! a page that was thrown back and the pace of an owner with one busy page. Each case reads the store's page write
//! calls: the pages of one call, in request order.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use super::cover_tests::{entry, hold, key_on, pages};
use super::tests::{periods, records};
use super::{Duties, Open, Periods};
use crate::failover::records::CoveragePage;
use crate::host::lane::Lane;
use crate::host::lane::tests::bounds;
use crate::host::serve::loop_tests::{ROUND_US, Stage, TestOwner, staged};
use crate::host::{Exit, HostGate};
use crate::storage::page_coverage::{Entry, page_of};
use crate::storage::store::sim::{MemLog, Shared};
use crate::storage::store::{AT_ONCE, Client, Item, Key, Outcome, Read, Store, Unavailable, Write};
use crate::storage::store_tests::{PAGES, client as store_client, shard};
use crate::storage::test_platform::TestPlatform;

/// The stage's store behind a log of its page write calls. `throttled` names a page whose next write the store
/// throttles.
#[derive(Clone)]
struct Calls {
    inner: Shared,
    log: Rc<RefCell<Vec<Vec<u16>>>>,
    throttled: Rc<Cell<Option<u16>>>,
}

impl Store for Calls {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.inner.read(key)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        if let Key::Page(_, page) = key {
            self.log.borrow_mut().push(vec![*page]);
            if self.throttled.get() == Some(*page) {
                self.throttled.set(None);
                return Outcome::Throttled;
            }
        }
        self.inner.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        let logged = self.log.borrow().len();
        let outcomes = (writes.iter())
            .map(|(key, write)| self.write(key, write))
            .collect();
        let call: Vec<u16> = self.log.borrow_mut().drain(logged..).flatten().collect();
        if !call.is_empty() {
            self.log.borrow_mut().push(call);
        }
        outcomes
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.inner.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.inner.request_us()
    }
}

type LapDuties<'w> = Duties<'w, Calls, MemLog, TestPlatform>;

fn lap_duties<'w>(stage: &Stage<'w>, periods: Periods) -> (LapDuties<'w>, Calls) {
    let store = Calls {
        inner: stage.store.clone(),
        log: Rc::default(),
        throttled: Rc::default(),
    };
    let lane = Lane::inline(
        Client::open(store.clone(), MemLog::default()).unwrap(),
        stage.storage,
    );
    let gates = (
        &HostGate::qualified(),
        crate::failover::reconcile::StandbyGate::qualified(),
    );
    let duties = Duties::new(gates, lane, records(), None, bounds(), periods);
    (duties, store)
}

/// Holds one INVALIDATE on each page of `on`: the `nth` key of that page.
fn hold_on(owner: &mut TestOwner<'_>, on: impl IntoIterator<Item = u16>, nth: usize) -> Vec<Entry> {
    let count = pages(owner);
    let held = on.into_iter().map(|page| entry(key_on(page, count, nth)));
    let held: Vec<Entry> = held.collect();
    held.iter().for_each(|entry| hold(owner, *entry));
    held
}

/// Moves the stored version of `page` under the tenure's basis, so the tenure's next write of it fails its
/// condition and a re-read of the page follows.
fn bump(store: &Shared, page: u16) {
    let mut client = store_client(store);
    let read: Read<CoveragePage> = client.read(Key::Page(shard(), page)).unwrap();
    let same = read.value().clone();
    client.replace(&read, same).unwrap();
}

/// One tenure over a shard of `count` pages. Behind each turn of the opened tenure `scene` reads the turn's page
/// write calls and its time, holds what the next turn is to find, and ends the tenure with `true`.
fn tenure(
    count: u16,
    periods: Periods,
    mut scene: impl for<'w> FnMut(&mut TestOwner<'w>, &LapDuties<'w>, &Calls, &[Vec<u16>], u64) -> bool,
) {
    PAGES.with(|pages| pages.set(count));
    staged(|mut stage| {
        let (mut duties, store) = lap_duties(&stage, periods);
        let (served, _) = stage.serve_until(
            |_, _, _| {},
            |owner, now| {
                let before = store.log.borrow().len();
                let exit = duties.turn(owner, now);
                if duties.open != Open::Opened {
                    return exit;
                }
                let calls = store.log.borrow()[before..].to_vec();
                match scene(owner, &duties, &store, &calls, now) {
                    true => Some(Exit::Stopped),
                    false => exit,
                }
            },
        );
        assert_eq!(served.exit, Exit::Stopped);
    });
}

/// The last job ended on page 4 of eight, and pages 2 and 6 wait. The next job's walk takes page 6 above its start,
/// passes the last page, goes on from the first page and takes page 2: one store call carries both. With `kept`,
/// the job follows a kept request, the re-read of page 4 behind its failed condition, and carries the same two
/// writes; page 4 is written again in the job behind it.
fn both_sides(kept: bool) {
    let (mut step, mut held) = (0, Vec::new());
    let mut log = Vec::new();
    tenure(8, periods(), |owner, duties, store, calls, _| {
        log.extend_from_slice(calls);
        held.retain(|entry| !duties.acknowledged().contains(entry));
        match step {
            0 => {
                if kept {
                    bump(&store.inner, 4);
                }
                held = hold_on(owner, [4], 0);
                step = 1;
            }
            1 if held.is_empty() || (kept && !duties.page_next.is_empty()) => {
                assert_eq!(
                    duties.page_after,
                    Some(4),
                    "the next walk begins above page 4"
                );
                held.extend(hold_on(owner, [2, 6], 0));
                step = 2;
            }
            _ => {}
        }
        step == 2 && held.is_empty()
    });
    let mut expected = vec![vec![4], vec![6, 2]];
    if kept {
        expected.push(vec![4]);
    }
    assert_eq!(log, expected, "the page write calls of the tenure");
}

#[test]
fn a_job_takes_the_waiting_pages_above_and_below_its_start_in_one_call() {
    both_sides(false);
}

#[test]
fn a_job_that_follows_a_kept_request_takes_the_waiting_pages_above_and_below_its_start_in_one_call()
{
    both_sides(true);
}

/// A walk from the first page of twenty-four takes page 4, and the walk behind it takes page 20, goes on from the
/// first page and takes nothing more: the page it took last stays page 20. Seventeen pages then wait, page 21 above
/// that page and pages 0 through 15 below it. The next job holds [`AT_ONCE`] requests in the walk's order, page 21
/// and the first fifteen pages below, and the job behind it begins above page 14 and takes page 15.
#[test]
fn a_full_job_takes_the_page_above_its_start_first_and_the_pages_from_the_first_page_behind_it() {
    let (mut step, mut held) = (0, Vec::new());
    let mut log = Vec::new();
    tenure(24, periods(), |owner, duties, _, calls, _| {
        assert!(calls.len() <= 1, "a job is one store call");
        log.extend_from_slice(calls);
        held.retain(|entry| !duties.acknowledged().contains(entry));
        match step {
            0 => {
                held = hold_on(owner, [4], 0);
                step = 1;
            }
            1 if held.is_empty() => {
                held = hold_on(owner, [20], 0);
                step = 2;
            }
            2 if held.is_empty() => {
                assert_eq!(
                    duties.page_after,
                    Some(20),
                    "the next walk begins above page 20"
                );
                held = hold_on(owner, (0..16).chain([21]), 0);
                step = 3;
            }
            _ => {}
        }
        step == 3 && held.is_empty()
    });
    let full: Vec<u16> = std::iter::once(21).chain(0..15).collect();
    assert_eq!(full.len(), AT_ONCE);
    assert_eq!(log, [vec![4], vec![20], full, vec![15]]);
}

const HOLD_VIEW_US: u64 = 64_000;
/// The hold of a page whose write was throttled once: a thirty-second of the view period.
const HOLD_US: u64 = HOLD_VIEW_US / 32;

fn hold_periods() -> Periods {
    use crate::storage::gate_fixture::{bounds_of, limits};
    let deadlines = (16_000, 6_400);
    Periods::new(
        &bounds_of(limits()),
        HOLD_VIEW_US,
        60 * HOLD_VIEW_US,
        deadlines,
    )
    .unwrap()
}

/// The store throttles the write of page 2 beside the committed writes of pages 3 and 4, so page 2 waits out its
/// hold below the page the job ended on, and the next job keeps its room. Page 6 then waits above that page. The
/// next job's walk takes page 6, goes on from the first page and passes over page 2: its call carries page 6
/// alone, inside the hold. Page 2 is written again no earlier than the hold's end.
#[test]
fn the_walk_that_goes_on_from_the_first_page_passes_over_a_page_inside_its_hold() {
    let (mut step, mut held) = (0, Vec::new());
    let (mut log, mut thrown_at) = (Vec::new(), 0);
    tenure(8, hold_periods(), |owner, duties, store, calls, now| {
        held.retain(|entry| !duties.acknowledged().contains(entry));
        match step {
            0 => {
                store.throttled.set(Some(2));
                held = hold_on(owner, [2, 3, 4], 0);
                step = 1;
            }
            1 if held.len() == 1 => {
                assert_eq!(duties.page_waiting, [2], "page 2 was thrown back");
                assert_eq!(
                    duties.page_after,
                    Some(4),
                    "the next walk begins above page 4"
                );
                assert_eq!(duties.page_most, AT_ONCE, "the next job has room");
                thrown_at = now;
                held.extend(hold_on(owner, [6], 0));
                step = 2;
            }
            _ => {}
        }
        log.extend(calls.iter().map(|call| (now, call.clone())));
        step == 2 && held.is_empty()
    });
    let pages: Vec<&[u16]> = log.iter().map(|(_, call)| call.as_slice()).collect();
    assert_eq!(pages, [&[2, 3, 4][..], &[6], &[2]], "the page write calls");
    let (above_at, again_at) = (log[1].0, log[2].0);
    assert!(
        above_at < thrown_at + HOLD_US,
        "page 6 is written inside the hold"
    );
    let bounds = HOLD_US..=HOLD_US + 10 * ROUND_US;
    assert!(bounds.contains(&(again_at - thrown_at)), "{again_at}");
}

/// A shard of one page, and an INVALIDATE held behind each of twelve turns. Each write of the page comes three
/// turns behind the one before, or later where another job has the lane: the turn that submits a write, the turn
/// that adopts it, and the turn whose walk passes the last page with an empty job and leaves the page to the next
/// turn. Once every entry is acknowledged, twenty idle turns call the store for no page.
#[test]
fn one_busy_page_is_written_once_in_three_turns_and_an_idle_owner_writes_no_page() {
    let (mut turns, mut idle) = (0, 0);
    let (mut held, mut at) = (Vec::new(), Vec::new());
    tenure(1, periods(), |owner, duties, _, calls, now| {
        held.retain(|entry| !duties.acknowledged().contains(entry));
        if turns < 12 {
            held.extend(hold_on(owner, [0], turns));
            turns += 1;
        }
        for call in calls {
            assert_eq!(call, &[0], "one request of the page in a call");
            at.push(now);
        }
        if held.is_empty() {
            assert!(calls.is_empty(), "an idle turn writes no page");
            idle += 1;
        }
        idle > 20
    });
    let gaps: Vec<u64> = at.windows(2).map(|pair| pair[1] - pair[0]).collect();
    assert!(gaps.len() >= 3, "{at:?}");
    assert_eq!(gaps.iter().min(), Some(&(3 * ROUND_US)), "{at:?}");
}

/// The last job ended on page 4 of eight. Page 6 holds sixty-six keys of one eight-byte prefix, so its write
/// carries the first sixty-five and the last one waits behind that flight, and page 2 holds one key. The walk
/// takes page 6 first, goes on from the first page, takes page 2 and reads page 6 once more: the page flies, so
/// the call holds one request of it, and the pair that waited goes out in the job behind.
#[test]
fn the_walk_takes_its_first_page_once_while_a_pair_of_that_page_waits_behind_its_flight() {
    let (mut step, mut held) = (0, Vec::new());
    let mut log = Vec::new();
    tenure(8, periods(), |owner, duties, _, calls, _| {
        log.extend_from_slice(calls);
        held.retain(|entry| !duties.acknowledged().contains(entry));
        match step {
            0 => {
                held = hold_on(owner, [4], 0);
                step = 1;
            }
            1 if held.is_empty() => {
                assert_eq!(
                    duties.page_after,
                    Some(4),
                    "the next walk begins above page 4"
                );
                let count = pages(owner);
                let mut key = [0x5a; 32];
                let on_six = (0_u32..).filter_map(|salt| {
                    key[8..12].copy_from_slice(&salt.to_le_bytes());
                    (page_of(&key, count) == 6).then_some(entry(key))
                });
                held = on_six.take(66).collect();
                held.iter().for_each(|entry| hold(owner, *entry));
                held.extend(hold_on(owner, [2], 0));
                step = 2;
            }
            _ => {}
        }
        step == 2 && held.is_empty()
    });
    assert_eq!(log, [vec![4], vec![6, 2], vec![6]]);
}
