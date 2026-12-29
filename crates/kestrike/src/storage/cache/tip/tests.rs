//! Tip pages over the simulated store: a successor's fence carries what an earlier tenure acknowledged, across
//! folds; a fenced-out tenure acknowledges nothing and replaces no body the store's tip names; an entry is
//! acknowledged only behind its tip write's acknowledged commit; and a fold whose swap or slot write has no
//! acknowledged outcome leaves a page that a successor reads whole.

use std::cell::{Cell, RefCell};
use std::collections::BTreeSet;
use std::num::NonZeroU16;

use super::super::super::seeded::SplitMix64;
use super::super::coverage::{
    ENTRY_LEN, Entry, Interval, Progress, Withdraw, encode_entries, page_of,
};
use super::{BODY_FIXED, TIP_FIXED, Tip, TipPages, body_parts, body_value};
use crate::storage::CacheVersion;
use crate::storage::store::sim::{Arm, Point, Shared, hooked};
use crate::storage::store::{Item, Key, Outcome, Store, Unavailable, Write};
use crate::storage::store_tests::shard;

const PAGES: NonZeroU16 = NonZeroU16::new(2).unwrap();
/// A tip of at most four entries beside a body of at most sixteen.
const SHAPE: (usize, usize) = (TIP_FIXED + 4 * ENTRY_LEN, BODY_FIXED + 16 * ENTRY_LEN);

/// Entry `n`, on page `n % 2`: the key holds `n` in its first eight bytes and the interval is `[n, n]`.
fn entry(n: u64) -> Entry {
    let mut key = [0xA5; 32];
    key[..8].copy_from_slice(&n.to_le_bytes());
    let interval = Interval::new(CacheVersion(n), CacheVersion(n)).unwrap();
    (key, interval)
}

/// The entries `2 * from, 2 * from + 2, ..`, `count` of them, all on page 0.
fn evens(from: u64, count: u64) -> Vec<Entry> {
    (from..from + count).map(|n| entry(2 * n)).collect()
}

/// A tenure of `session` that fenced both pages over `store`.
fn fenced<S: Store>(store: &mut S, session: u64) -> TipPages {
    let mut pages = TipPages::new(shard(), PAGES, session, SHAPE).unwrap();
    for page in 0..PAGES.get() {
        let fences = (0..8).any(|_| pages.fence(store, page) == Ok(Progress::Done));
        assert!(fences, "page {page} fences under session {session}");
    }
    assert!(pages.complete());
    pages
}

/// Covers each of `entries` in a write of its own, each acknowledged at its first step.
fn cover_each(pages: &mut TipPages, store: &mut Shared, entries: &[Entry]) {
    for entry in entries {
        assert_eq!(pages.cover(store, &[*entry]), Ok(Progress::Done));
    }
}

/// The entries a new tenure of `session` reads on `page`, in order.
fn read_by(store: &Shared, session: u64, page: u16) -> Option<Vec<Entry>> {
    fenced(&mut store.clone(), session).entries(page)
}

/// A successor reads every entry the earlier tenure acknowledged, in the order of the acknowledgments, with
/// ten entries on a page whose tip holds four: the fifth and the tenth write fold. A fold that kept the tip's
/// entries out of its body, or the earlier body's, or a fence that read no body, loses an entry here.
#[test]
fn a_successor_reads_every_acknowledged_entry_across_folds() {
    let mut store = Shared::new();
    let mut first = fenced(&mut store, 1);
    let (even, odd) = (evens(0, 10), [entry(1), entry(3)]);
    cover_each(&mut first, &mut store, &even);
    cover_each(&mut first, &mut store, &odd);
    assert_eq!(first.entries(0), Some(even.clone()));
    let tip = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
    let tip = Tip::decode(&tip.unwrap().value).unwrap();
    assert_eq!(
        tip.body.map(|named| (named.slot, named.generation)),
        Some((1, 2))
    );
    assert!(tip.entries.is_empty(), "the tenth write folded the tip");
    assert_eq!(read_by(&store, 2, 0), Some(even));
    assert_eq!(read_by(&store, 3, 1), Some(odd.to_vec()));
}

/// A tenure that a successor fenced out acknowledges no entry, by a tip write or by a fold, and withdraws at the
/// later fence. A third tenure reads what the first acknowledged ahead of the second's fence and what the second
/// acknowledged, and no entry of the first's later steps. A fence that wrote no tip would let the first
/// tenure's later write commit.
#[test]
fn a_fenced_out_tenure_acknowledges_nothing() {
    let mut store = Shared::new();
    let mut first = fenced(&mut store, 1);
    let early = evens(0, 6);
    cover_each(&mut first, &mut store, &early);
    let mut second = fenced(&mut store, 2);
    let late = evens(100, 5);
    assert_eq!(
        first.cover(&mut store, &late[..1]),
        Ok(Progress::Unresolved)
    );
    let deposed = Withdraw::NewerFence { page: 0, fence: 2 };
    assert_eq!(first.cover(&mut store, &late[..1]), Err(deposed));
    assert_eq!(first.cover(&mut store, &late), Err(deposed));
    assert_eq!(first.entries(0), None);
    let own = evens(200, 6);
    cover_each(&mut second, &mut store, &own);
    let read = read_by(&store, 3, 0).unwrap();
    let held: BTreeSet<Entry> = read.iter().copied().collect();
    let acknowledged: BTreeSet<Entry> = early.iter().chain(&own).copied().collect();
    assert_eq!((read.len(), held), (12, acknowledged));
}

/// NAMED-BODY-STANDS against a fenced-out tenure that holds a version of each slot. The first tenure folds
/// twice, so it wrote both slots and its tip names slot 1. The second fences and folds five entries into slot 0,
/// which its tip then names. The first tenure's next fold aims at slot 0, the slot its own tip does not name: its
/// exact-version write fails, its read of the slot shows the second tenure's session, and it withdraws. A
/// third tenure reads the second's body whole. A slot write that took no exact version, or went on past a later
/// session's value, replaces the body the store's tip names, and the third tenure's fence refuses the page.
#[test]
fn a_fenced_out_tenure_replaces_no_body_the_tip_names() {
    let mut store = Shared::new();
    let mut first = fenced(&mut store, 1);
    let early = evens(0, 10);
    cover_each(&mut first, &mut store, &early);
    let mut second = fenced(&mut store, 2);
    let own = evens(100, 6);
    assert_eq!(second.cover(&mut store, &own[..5]), Ok(Progress::Done));
    let slot = Key::Page(shard(), PAGES.get());
    let body = store.0.borrow().current(&slot).cloned().unwrap();
    assert_eq!(
        body_parts(&body.value).map(|(session, generation, _)| (session, generation)),
        Some((2, 3))
    );
    let late = evens(200, 5);
    assert_eq!(first.cover(&mut store, &late), Ok(Progress::Unresolved));
    let deposed = Withdraw::NewerFence { page: 0, fence: 2 };
    assert_eq!(first.cover(&mut store, &late), Err(deposed));
    assert_eq!(store.0.borrow().current(&slot), Some(&body));
    assert_eq!(second.cover(&mut store, &own[5..]), Ok(Progress::Done));
    let read: BTreeSet<Entry> = read_by(&store, 3, 0).unwrap().into_iter().collect();
    assert_eq!(read, early.iter().chain(&own).copied().collect());
}

/// A tenure deposed between its fence write and its read of the named body withdraws at the later fence. Behind
/// the second tenure's fence write a third fences and folds twice, so the slot that the second's tip names
/// holds the third's body. A fence that judges the body ahead of its session reports a defective page.
#[test]
fn a_tenure_deposed_inside_its_fence_withdraws_at_the_later_fence() {
    let mut store = Shared::new();
    let mut first = fenced(&mut store, 1);
    assert_eq!(first.cover(&mut store, &evens(0, 5)), Ok(Progress::Done));
    let mut later = store.clone();
    let depose = move || {
        let mut third = fenced(&mut later, 3);
        for from in [100, 200] {
            let step = third.cover(&mut later, &evens(from, 5));
            assert_eq!(step, Ok(Progress::Done));
        }
    };
    let mut deposing = hooked(&store, Key::Page(shard(), 0), Point::AfterWrite, depose);
    let mut second = TipPages::new(shard(), PAGES, 2, SHAPE).unwrap();
    let deposed = Withdraw::NewerFence { page: 0, fence: 3 };
    assert_eq!(second.fence(&mut deposing, 0), Err(deposed));
}

/// The arms that give a write's caller no acknowledged commit: the four unknown outcomes, a write that applies
/// at the store's next request, one that applies at the release, and one that never reaches the store.
fn unacknowledged() -> impl Iterator<Item = Arm> {
    let unknown = crate::storage::store_tests::UNKNOWN;
    (unknown.into_iter()).chain([Arm::Delay, Arm::Hold, Arm::Unavailable])
}

/// Repeats the step of `entries` until it is acknowledged, within four steps.
fn cover_within<S: Store>(pages: &mut TipPages, store: &mut S, entries: &[Entry], arm: Arm) {
    let acknowledged = (0..4).any(|_| pages.cover(store, entries) == Ok(Progress::Done));
    assert!(
        acknowledged,
        "{arm:?}: the step is acknowledged within four repeats"
    );
}

/// ACK-ON-COMMIT: a tip write with no acknowledged commit acknowledges nothing, and the step that is
/// acknowledged made the tip's last commit itself, with the entry under the tenure's fence. A step that took a
/// read of its earlier write's value for the acknowledgment leaves a last commit that no reply acknowledged. A
/// successor reads the entry once: the repeated step writes no second copy.
#[test]
fn an_entry_is_acknowledged_behind_its_tip_write_s_acknowledged_commit() {
    for arm in unacknowledged() {
        let mut store = Shared::new();
        let mut pages = fenced(&mut store, 1);
        let key = Key::Page(shard(), 0);
        store.schedule(arm);
        let step = pages.cover(&mut store, &[entry(0)]);
        assert_eq!(step, Ok(Progress::Unresolved), "{arm:?}");
        cover_within(&mut pages, &mut store, &[entry(0)], arm);
        {
            let sim = store.0.borrow();
            let last = sim.commit_count(&key);
            assert_eq!(sim.acknowledged(&key).last(), Some(&last), "{arm:?}");
            let tip = Tip::decode(&sim.current(&key).unwrap().value).unwrap();
            assert_eq!((tip.fence, tip.entries.len()), (1, ENTRY_LEN), "{arm:?}");
        }
        store.release();
        assert_eq!(read_by(&store, 2, 0), Some(vec![entry(0)]), "{arm:?}");
    }
}

/// ONE-UNSETTLED: the fifth entry folds a tip of four, and the fold's swap takes an arm with no acknowledged
/// commit. The next step brings one entry more and settles that swap first, so the body the swap names holds
/// the five entries when the swap commits, early or late, and a successor reads the six in order. A step that
/// folded again over the unsettled swap writes six entries into the slot that the first swap names by the
/// checksum of five, and the successor's fence refuses the page where the first swap commits ahead.
#[test]
fn a_fold_s_unsettled_swap_is_settled_ahead_of_the_next_write() {
    for arm in unacknowledged() {
        let mut store = Shared::new();
        let mut pages = fenced(&mut store, 1);
        cover_each(&mut pages, &mut store, &evens(0, 4));
        // The fold reads slot 0, writes it and swaps the tip, in that order.
        for arm in [Arm::Pass, Arm::Pass, arm] {
            store.schedule(arm);
        }
        let six = evens(0, 6);
        let step = pages.cover(&mut store, &six[4..5]);
        assert_eq!(step, Ok(Progress::Unresolved), "{arm:?}");
        cover_within(&mut pages, &mut store, &six[4..], arm);
        store.release();
        assert_eq!(read_by(&store, 2, 0), Some(six), "{arm:?}");
    }
}

/// ONE-UNSETTLED on a write that changes no value. The step of an entry the page holds writes the tip's value
/// again; that write is parked, and it commits right behind the next step's read of the tip, which shows the
/// value at the version the parked write expects. The tenure sends the write again and goes on. A step that
/// adopts the parked write by its value alone takes a version whose write has not committed, and the tenure
/// withdraws at the tip its next read shows.
#[test]
fn a_confirming_write_that_commits_behind_a_read_withdraws_no_tenure() {
    let mut store = Shared::new();
    let mut pages = fenced(&mut store, 1);
    cover_each(&mut pages, &mut store, &[entry(0)]);
    store.schedule(Arm::Hold);
    let step = pages.cover(&mut store, &[entry(0)]);
    assert_eq!(step, Ok(Progress::Unresolved));
    let parked = store.clone();
    let release = move || drop(parked.release());
    let mut late = hooked(&store, Key::Page(shard(), 0), Point::AfterRead, release);
    cover_within(&mut pages, &mut late, &[entry(2)], Arm::Hold);
    assert_eq!(read_by(&store, 2, 0), Some(vec![entry(0), entry(2)]));
}

/// NAMED-BODY-STANDS on the tenure's own writes: a fold whose slot write has no acknowledged commit swaps no
/// tip, and the repeated step writes the slot again ahead of its swap. A fold that swapped behind an
/// unacknowledged slot write names a body that the slot does not hold where the write never commits.
#[test]
fn a_fold_swaps_only_behind_its_slot_write_s_acknowledged_commit() {
    for arm in unacknowledged() {
        let mut store = Shared::new();
        let mut pages = fenced(&mut store, 1);
        cover_each(&mut pages, &mut store, &evens(0, 4));
        let key = Key::Page(shard(), 0);
        let before = store.0.borrow().commit_count(&key);
        for arm in [Arm::Pass, arm] {
            store.schedule(arm);
        }
        let five = evens(0, 5);
        let step = pages.cover(&mut store, &five[4..]);
        assert_eq!(step, Ok(Progress::Unresolved), "{arm:?}");
        assert_eq!(store.0.borrow().commit_count(&key), before, "{arm:?}");
        cover_within(&mut pages, &mut store, &five[4..], arm);
        store.release();
        assert_eq!(read_by(&store, 2, 0), Some(five), "{arm:?}");
    }
}

/// TIP-DECIDES: a page is adopted with the body its tip names or not at all. The slot of a tip that names five
/// entries at generation 1 holds, in turn, the entries at another generation, four of them, and the five with
/// one bit of the last interval changed, and each successor refuses the page. Behind the named body's own
/// value the page fences again. A fence that adopts whatever the slot holds takes the other values.
#[test]
fn a_named_body_that_its_slot_does_not_hold_is_refused() {
    let mut store = Shared::new();
    let mut pages = fenced(&mut store, 1);
    let five = evens(0, 5);
    assert_eq!(pages.cover(&mut store, &five), Ok(Progress::Done));
    let slot = Key::Page(shard(), PAGES.get());
    let mut replaced = |value: Vec<u8>, session: u64| {
        let expect = store.0.borrow().current(&slot).unwrap().version;
        let written = store.write(&slot, &Write::Exact { expect, value });
        assert!(matches!(written, Outcome::Committed(_)));
        let mut pages = TipPages::new(shard(), PAGES, session, SHAPE).unwrap();
        pages.fence(&mut store, 0)
    };
    let entries = encode_entries(&five);
    let mut changed = body_value(1, 1, &entries);
    *changed.last_mut().unwrap() ^= 1;
    let refused = Err(Withdraw::Malformed { page: 0 });
    assert_eq!(replaced(body_value(1, 2, &entries), 2), refused);
    assert_eq!(
        replaced(body_value(1, 1, &entries[ENTRY_LEN..]), 3),
        refused
    );
    assert_eq!(replaced(changed, 4), refused);
    assert_eq!(replaced(body_value(1, 1, &entries), 5), Ok(Progress::Done));
}

/// PAGE-CAP: entries that arrive one a write fold at the fifth, the tenth and the fifteenth, into bodies of
/// five, ten and fifteen entries. Nineteen stand, fifteen in the body and four in the tip, and the twentieth
/// would fold a body of twenty past the sixteen it may hold, so it saturates the page. The saturated page
/// acknowledges each later entry, and a successor reads it saturated and the other page's entry as it was.
#[test]
fn a_fold_past_the_body_s_bytes_saturates_its_page_alone() {
    let mut store = Shared::new();
    let mut pages = fenced(&mut store, 1);
    cover_each(&mut pages, &mut store, &[entry(1)]);
    let twenty = evens(0, 20);
    cover_each(&mut pages, &mut store, &twenty[..19]);
    assert_eq!(pages.entries(0), Some(twenty[..19].to_vec()));
    cover_each(&mut pages, &mut store, &twenty[19..]);
    assert_eq!(pages.entries(0), None);
    cover_each(&mut pages, &mut store, &[entry(400)]);
    let tip = store.0.borrow().current(&Key::Page(shard(), 0)).cloned();
    let tip = Tip::decode(&tip.unwrap().value).unwrap();
    assert!(tip.saturated && tip.body.is_none() && tip.entries.is_empty());
    let successor = fenced(&mut store, 2);
    assert_eq!(successor.entries(0), None);
    assert_eq!(successor.entries(1), Some(vec![entry(1)]));
}

/// One history of tenures that follow one another on one store, and the draws that make it.
struct History {
    store: Shared,
    draws: RefCell<SplitMix64>,
    /// The tenures in the order of their sessions, the newest last.
    tenures: Vec<RefCell<TipPages>>,
    /// The entries drawn so far, each new.
    drawn: Cell<u64>,
    acknowledged: RefCell<BTreeSet<Entry>>,
}

/// The store as a tenure of the history meets it. Ahead of one request in eight a whole step of another tenure
/// runs, so steps interleave at their requests. One read in eight is unavailable, half the writes take an arm
/// with no acknowledged commit or a second delivery, and the parked writes are released right behind one read
/// in four.
struct Met<'a>(&'a History);

impl Store for Met<'_> {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.0.meet();
        let mut store = self.0.store.clone();
        if self.0.below(8) == 0 {
            store.schedule(Arm::Unavailable);
        }
        let read = store.read(key);
        if self.0.below(4) == 0 {
            store.release();
        }
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.0.meet();
        let arm = match self.0.below(16) {
            0 => Arm::Timeout { commit: true },
            1 => Arm::Timeout { commit: false },
            2 => Arm::Failure { commit: true },
            3 => Arm::Failure { commit: false },
            4 => Arm::Delay,
            5 => Arm::Reorder,
            6 => Arm::Hold,
            7 => Arm::Duplicate,
            _ => Arm::Pass,
        };
        let mut store = self.0.store.clone();
        store.schedule(arm);
        store.write(key, write)
    }

    fn namespace(&self) -> crate::failover::records::Namespace {
        self.0.store.namespace()
    }
}

impl History {
    fn below(&self, bound: u64) -> u64 {
        self.draws.borrow_mut().below(bound)
    }

    fn meet(&self) {
        if self.below(8) == 0 {
            self.step();
        }
    }

    /// Runs one step of a drawn tenure, or none where that tenure's own request met this step. The newest tenure
    /// fences its pages until both are fenced. Every other step covers one to six new entries of one page,
    /// repeated up to six times. Only a tenure that a later one follows may withdraw, and at a later fence alone.
    fn step(&self) {
        let at = self.below(self.tenures.len() as u64) as usize;
        let newest = at + 1 == self.tenures.len();
        let Ok(mut tenure) = self.tenures[at].try_borrow_mut() else {
            return;
        };
        if newest && !tenure.complete() {
            for page in 0..PAGES.get() {
                let step = tenure.fence(&mut Met(self), page);
                assert!(step.is_ok(), "the newest tenure: {step:?}");
            }
            return;
        }
        let page = self.below(2);
        let entries: Vec<Entry> = (0..=self.below(6))
            .map(|_| {
                self.drawn.set(self.drawn.get() + 1);
                entry(2 * self.drawn.get() + page)
            })
            .collect();
        for _ in 0..6 {
            match tenure.cover(&mut Met(self), &entries) {
                Ok(Progress::Done) => {
                    self.acknowledged.borrow_mut().extend(entries);
                    return;
                }
                Ok(Progress::Unresolved) => {}
                Err(Withdraw::NewerFence { .. }) if !newest => return,
                Err(other) => panic!("tenure {at} of {}: {other:?}", self.tenures.len()),
            }
        }
    }
}

/// Four tenures follow one another on one store, their steps interleaved at their requests, under arms that
/// lose, delay, reorder, park and repeat writes, and each fenced-out tenure goes on taking steps beside its
/// successors. A last tenure then fences both pages with no arm and reads every entry that a step acknowledged.
/// A page whose tip names a body its slot does not hold fails that fence, and an acknowledgment whose tip write
/// a successor's fence did not carry leaves its entry out of the read.
#[test]
fn every_acknowledged_entry_stands_behind_drawn_arms_and_fenced_out_tenures() {
    // No history of these draws fills a body of 1,024 entries, so no page saturates.
    let shape = (TIP_FIXED + 4 * ENTRY_LEN, BODY_FIXED + 1024 * ENTRY_LEN);
    for seed in 0..256 {
        let mut history = History {
            store: Shared::new(),
            draws: RefCell::new(SplitMix64::new(seed)),
            tenures: Vec::new(),
            drawn: Cell::new(0),
            acknowledged: RefCell::default(),
        };
        for session in 1..=4 {
            let tenure = TipPages::new(shard(), PAGES, session, shape).unwrap();
            history.tenures.push(RefCell::new(tenure));
            for _ in 0..40 {
                history.step();
            }
        }
        let mut store = history.store.clone();
        store.release();
        let mut last = TipPages::new(shard(), PAGES, 9, shape).unwrap();
        for page in 0..PAGES.get() {
            assert_eq!(
                last.fence(&mut store, page),
                Ok(Progress::Done),
                "seed {seed}"
            );
        }
        for entry in history.acknowledged.borrow().iter() {
            let held = last.entries(page_of(&entry.0, PAGES)).unwrap();
            assert!(held.contains(entry), "seed {seed}: {entry:?}");
        }
    }
}
