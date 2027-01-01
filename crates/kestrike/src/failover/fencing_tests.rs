//! A fencing reports completion only with every page fenced.
//!
//! Each test scripts the simulated store, one arm per request, so that
//! some page of a shard record fences in the first `fence_all` pass while
//! another page stays unresolved: its read returns no value, its fence
//! write has an unknown outcome, or its fence write fails its condition.
//! The pass must report `Progress::Unresolved` and leave that page
//! unfenced, `Fencing::fenced` must refuse `FenceRefused::Unresolved`
//! naming the lowest unfenced page once its rounds are spent, and the
//! fresh activation must refuse `Check::UnresolvedPage` for the same page.
//!
//! A pass over the unfenced pages issues one read per page in page order,
//! then one write per page whose read returned a value, in page order. The
//! scripts below follow that order, and each test checks the store's
//! commit counts so that a script that reached other requests than the
//! ones it names fails.
//!
//! Each counterpart runs the same script with the unresolved page
//! resolving inside the rounds, and ends with every page fenced under the
//! tenure's session and the coverage present.
//!
//! Each test computes what the step left into plain values, lets the store
//! and the fixtures go, and asserts last.

use core::num::{NonZeroU16, NonZeroU32};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex};

use super::fresh::tests::{
    Card, Log, fresh_of, holder, plane, records, shard_record, volume_record,
};
use super::fresh::{Check, FENCE_ROUNDS, Refusals};
use super::records::{CodecError, Namespace, PageFormat, ShardRecord};
use crate::host::agent::RESTART_GRACE_US;
use crate::host::supervise::{BACKOFF_CAP_US, BACKOFF_US};
use crate::storage::page_coverage::{
    FENCE_CALL_US, FENCE_LIMIT_US, FENCE_PACE_US, FENCE_SPAN_US, FENCE_WAIT_US, FenceRefused,
    Fencing, Progress, Withdraw, fence_calls, fence_fits,
};
use crate::storage::seeded::SplitMix64;
use crate::storage::session_at;
use crate::storage::store::sim::{Arm, Counting, MemLog, Requests, Shared};
use crate::storage::store::{
    Client, Item, Key, Outcome, Store, StoreError, Unavailable, Watch, Write,
};
use crate::storage::store_tests::{client, record, shard};

/// The intervals of one key the fencing keeps on a page; only the census test plants an interval, through the store.
const INTERVALS: usize = 4;

/// The requests a fresh activation issues before its first fencing pass.
const BEFORE_FENCING: usize = 5;

/// What a fencing holds, as plain values.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Held {
    /// Each page's known fence in page order, `None` while the page is unfenced.
    fences: Vec<Option<u64>>,
    complete: bool,
    /// `coverage()` is present, which opens FILL admission.
    coverage: bool,
}

fn held(fencing: &Fencing) -> Held {
    Held {
        fences: (0..fencing.pages().get())
            .map(|page| fencing.known(page).map(|read| read.value().fence))
            .collect(),
        complete: fencing.complete(),
        coverage: fencing.coverage().is_some(),
    }
}

/// A fencing with every page fenced under `own`.
fn all_fenced(own: u64, pages: usize) -> Held {
    Held {
        fences: vec![Some(own); pages],
        complete: true,
        coverage: true,
    }
}

/// The shard record of `store_tests` with `pages` coverage pages.
fn record_of(pages: u16) -> ShardRecord {
    ShardRecord {
        pages: NonZeroU16::new(pages).unwrap(),
        ..record()
    }
}

/// A store holding `record` and its pages, each page committed once.
fn seeded_with(record: ShardRecord) -> Shared {
    let store = Shared::new();
    client(&store).create_shard(record).unwrap();
    store
}

fn schedule(store: &Shared, arms: &[Arm]) {
    for &arm in arms {
        store.schedule(arm);
    }
}

/// The commits of each of the shard's first `pages` pages: 1 from the seeding, and one more per applied write.
fn commits(store: &Shared, pages: u16) -> Vec<usize> {
    (0..pages)
        .map(|page| store.0.borrow().commit_count(&Key::Page(shard(), page)))
        .collect()
}

/// `rounds` copies of `round`, one after another.
fn repeated(round: &[Arm], rounds: usize) -> Vec<Arm> {
    round.repeat(rounds)
}

/// The outcome of `Fencing::fenced` over a record of `pages` pages under the script `arms`, with the tenure's
/// session and each page's commits.
fn fenced_under(pages: u16, arms: &[Arm]) -> (Result<Held, FenceRefused>, u64, Vec<usize>) {
    let record = record_of(pages);
    let store = seeded_with(record);
    let session = session_at(record.generation.get(), 0);
    schedule(&store, arms);
    let outcome = Fencing::fenced(
        &mut client(&store),
        &record,
        &session,
        INTERVALS,
        FENCE_ROUNDS,
    )
    .map(|fencing| held(&fencing));
    (outcome, session.get(), commits(&store, pages))
}

/// Page 0 fences in the first round and page 1's read returns no value in every round: the refusal names
/// page 1, and page 1 was never written.
#[test]
fn a_read_with_no_value_in_every_round_refuses_unresolved_naming_that_page() {
    let mut arms = vec![Arm::Pass, Arm::Unavailable, Arm::Pass];
    arms.extend(repeated(&[Arm::Unavailable], FENCE_ROUNDS - 1));
    let (outcome, _, commits) = fenced_under(2, &arms);
    assert_eq!(
        commits,
        [2, 1],
        "the script fences page 0 once and writes page 1 never"
    );
    assert_eq!(
        outcome,
        Err(FenceRefused::Unresolved { page: 1 }),
        "page 1 is unfenced when the budget covers no further pass, so the fencing is not complete"
    );
}

/// The same script with page 1's read returning its value in the last round: every page is fenced.
#[test]
fn a_read_that_returns_in_the_last_round_completes_the_fencing() {
    let mut arms = vec![Arm::Pass, Arm::Unavailable, Arm::Pass];
    arms.extend(repeated(&[Arm::Unavailable], FENCE_ROUNDS - 2));
    arms.extend([Arm::Pass, Arm::Pass]);
    let (outcome, own, commits) = fenced_under(2, &arms);
    assert_eq!(commits, [2, 2], "the script fences each page once");
    assert_eq!(outcome, Ok(all_fenced(own, 2)));
}

/// Page 1 fences in the first round and page 0's read returns no value in every round: the refusal names
/// page 0, so a fenced higher page does not complete the fencing either.
#[test]
fn an_unresolved_first_page_refuses_while_a_later_page_is_fenced() {
    let mut arms = vec![Arm::Unavailable, Arm::Pass, Arm::Pass];
    arms.extend(repeated(&[Arm::Unavailable], FENCE_ROUNDS - 1));
    let (outcome, _, commits) = fenced_under(2, &arms);
    assert_eq!(
        commits,
        [1, 2],
        "the script fences page 1 once and writes page 0 never"
    );
    assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 0 }));
}

/// On three pages, page 0 fences in the first round and the reads of pages 1 and 2 return no value in every
/// round: the refusal names page 1, the lowest unfenced page.
#[test]
fn two_unresolved_pages_refuse_naming_the_lowest() {
    let mut arms = vec![Arm::Pass, Arm::Unavailable, Arm::Unavailable, Arm::Pass];
    arms.extend(repeated(
        &[Arm::Unavailable, Arm::Unavailable],
        FENCE_ROUNDS - 1,
    ));
    let (outcome, _, commits) = fenced_under(3, &arms);
    assert_eq!(commits, [2, 1, 1], "the script fences page 0 alone");
    assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 1 }));
}

/// On three pages, pages 0 and 2 fence in the first round and page 1's fence write is unavailable in every
/// round, an unknown outcome that does not apply: the refusal names page 1 between two fenced pages.
#[test]
fn a_fence_write_with_an_unknown_outcome_in_every_round_refuses_unresolved() {
    let mut arms = vec![
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Unavailable,
        Arm::Pass,
    ];
    arms.extend(repeated(&[Arm::Pass, Arm::Unavailable], FENCE_ROUNDS - 1));
    let (outcome, _, commits) = fenced_under(3, &arms);
    assert_eq!(
        commits,
        [2, 1, 2],
        "the script fences pages 0 and 2 once and applies no write of page 1"
    );
    assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 1 }));
}

/// The same script with page 1's fence write acknowledged in the last round: every page is fenced.
#[test]
fn a_fence_write_acknowledged_in_the_last_round_completes_the_fencing() {
    let mut arms = vec![
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Pass,
        Arm::Unavailable,
        Arm::Pass,
    ];
    arms.extend(repeated(&[Arm::Pass, Arm::Unavailable], FENCE_ROUNDS - 2));
    arms.extend([Arm::Pass, Arm::Pass]);
    let (outcome, own, commits) = fenced_under(3, &arms);
    assert_eq!(commits, [2, 2, 2], "the script fences each page once");
    assert_eq!(outcome, Ok(all_fenced(own, 3)));
}

/// One `fence_all` pass per cause the property names, on one fencing whose page 0 fenced in the first pass.
/// Page 1's fence write times out after it commits (an unknown outcome), then its read returns the version
/// before that commit so the write fails its condition, then its read returns no value, then its write is
/// unavailable. Every such pass reports `Unresolved` and leaves page 1 unfenced, the fencing incomplete and
/// the coverage absent. The next pass, with no fault, reports `Done` with every page fenced.
#[test]
fn each_unresolved_cause_reports_unresolved_and_keeps_the_page_unfenced() {
    const PASSES: [(&str, &[Arm]); 4] = [
        (
            "unknown outcome of a write that committed",
            &[
                Arm::Pass,
                Arm::Pass,
                Arm::Pass,
                Arm::Timeout { commit: true },
            ],
        ),
        ("failed condition", &[Arm::StaleRead, Arm::Pass]),
        ("read with no value", &[Arm::Unavailable]),
        (
            "unknown outcome of a write that did not apply",
            &[Arm::Pass, Arm::Unavailable],
        ),
    ];
    let record = record();
    let store = seeded_with(record);
    let session = session_at(record.generation.get(), 0);
    let own = session.get();
    let mut client = client(&store);
    let mut fencing = Fencing::new(&record, &session, INTERVALS).unwrap();
    let mut seen = Vec::new();
    for (cause, arms) in PASSES {
        schedule(&store, arms);
        let progress = fencing.fence_all(&mut client);
        seen.push((cause, progress, held(&fencing), commits(&store, 2)));
    }
    let last: Result<Progress, Withdraw> = fencing.fence_all(&mut client);
    let after = (last, held(&fencing), commits(&store, 2));
    drop((client, store));

    let unfenced = Held {
        fences: vec![Some(own), None],
        complete: false,
        coverage: false,
    };
    // Page 1's timed-out fence write is its second commit, and no unresolved pass adds another.
    let expected: Vec<_> = PASSES
        .iter()
        .map(|&(cause, _)| {
            (
                cause,
                Ok(Progress::Unresolved),
                unfenced.clone(),
                vec![2, 2],
            )
        })
        .collect();
    assert_eq!(
        seen, expected,
        "a pass that leaves page 1 unfenced reports Unresolved and adopts nothing for it"
    );
    assert_eq!(
        after,
        (Ok(Progress::Done), all_fenced(own, 2), vec![2, 3]),
        "the pass that fences page 1 reports Done"
    );
}

/// How a fresh activation over the two-page shard record ended under a script of the fencing's requests.
#[derive(Debug, PartialEq, Eq)]
struct Activation {
    /// The fencing the activation returned with whether each page's fence is the activation's session, or the
    /// refusing check.
    outcome: Result<(Held, bool), Check>,
    commits: Vec<usize>,
    /// The last refusal the activation recorded.
    recorded: Option<Check>,
}

fn activate_under(fencing_arms: &[Arm]) -> Activation {
    let store = super::fresh::tests::store(shard_record(0), volume_record());
    schedule(&store, &[Arm::Pass; BEFORE_FENCING]);
    schedule(&store, fencing_arms);
    let log = Log::default();
    let mut refusals = Refusals::default();
    let outcome = fresh_of(shard(), holder())
        .run(
            &mut client(&store),
            &mut plane(),
            &mut records(&log),
            &mut Card::new(&log),
            &mut refusals,
        )
        .map(|activated| {
            let held = held(activated.fencing());
            let own = Some(activated.session().get());
            let fenced_as_own = held.fences.iter().all(|&fence| fence == own);
            (held, fenced_as_own)
        })
        .map_err(|refused| refused.check);
    Activation {
        outcome,
        commits: commits(&store, 2),
        recorded: refusals.last,
    }
}

/// Through the fresh activation: page 0 fences in the first round and page 1's read returns no value in
/// every round, so the activation refuses `UnresolvedPage` for page 1 and records that refusal.
#[test]
fn a_fresh_activation_refuses_an_unresolved_page_after_its_rounds() {
    let mut arms = vec![Arm::Pass, Arm::Unavailable, Arm::Pass];
    arms.extend(repeated(&[Arm::Unavailable], FENCE_ROUNDS - 1));
    let activation = activate_under(&arms);
    assert_eq!(
        activation,
        Activation {
            outcome: Err(Check::UnresolvedPage { page: 1 }),
            commits: vec![2, 1],
            recorded: Some(Check::UnresolvedPage { page: 1 }),
        },
        "an activation with page 1 unfenced does not return a tenure"
    );
}

/// The same activation with page 1's read returning its value in the last round: it returns a tenure whose
/// fencing holds every page under the activation's session, with the coverage present.
#[test]
fn a_fresh_activation_completes_when_the_page_resolves_in_the_last_round() {
    let mut arms = vec![Arm::Pass, Arm::Unavailable, Arm::Pass];
    arms.extend(repeated(&[Arm::Unavailable], FENCE_ROUNDS - 2));
    arms.extend([Arm::Pass, Arm::Pass]);
    let activation = activate_under(&arms);
    let fences = activation
        .outcome
        .as_ref()
        .map(|(held, _)| held.fences.clone());
    let expected = Held {
        fences: fences.clone().unwrap_or_default(),
        complete: true,
        coverage: true,
    };
    assert_eq!(
        activation,
        Activation {
            outcome: Ok((expected, true)),
            commits: vec![2, 2],
            recorded: None,
        }
    );
    assert_eq!(
        fences.map(|fences| fences.iter().filter(|fence| fence.is_some()).count()),
        Ok(2),
        "both pages are fenced"
    );
}

/// The page census counts the saturated pages of the page count and the encoded bytes of the largest page of the
/// record's page capacity, over the pages the tenure fenced, and reads `None` before every page is known. A
/// saturated middle page counts one saturated page, a middle page that holds one interval is the largest while the
/// first and last pages stay empty, and a clean twin counts none at the empty page's size.
#[test]
fn the_page_census_counts_saturated_pages_and_the_largest_page() {
    use crate::failover::records::CoveragePage;
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Interval, encode_entries};
    let mut key = [0; 32];
    key[0] = 1;
    let interval = Interval::new(CacheVersion(3), CacheVersion(5)).unwrap();
    let grown = encode_entries(&[(key, interval)]);
    for (saturate, grow) in [(false, false), (true, false), (false, true)] {
        let record = record_of(3);
        let store = seeded_with(record);
        if saturate || grow {
            let page = Key::Page(shard(), 1);
            let mut writer = client(&store);
            let read = writer.read::<CoveragePage>(page).unwrap();
            let edited = CoveragePage {
                saturated: saturate,
                entries: if grow {
                    grown.clone()
                } else {
                    read.value().entries.clone()
                },
                ..read.value().clone()
            };
            writer.replace(&read, edited).unwrap();
        }
        let session = session_at(record.generation.get(), 0);
        let unfenced = Fencing::new(&record, &session, INTERVALS).unwrap();
        assert_eq!(unfenced.census(), None, "no page is known before the fence");
        let fencing = Fencing::fenced(
            &mut client(&store),
            &record,
            &session,
            INTERVALS,
            FENCE_ROUNDS,
        )
        .unwrap();
        let empty = CoveragePage::default().encoded_len();
        let largest = CoveragePage {
            entries: grown.clone(),
            ..CoveragePage::default()
        }
        .encoded_len();
        assert!(largest > empty, "the interval grows the page");
        assert_eq!(
            fencing.census(),
            Some(crate::storage::page_coverage::PageCensus {
                saturated: usize::from(saturate),
                pages: 3,
                largest: if grow { largest } else { empty },
                capacity: record.page_cap.get() as usize,
            }),
            "saturate: {saturate}, grow: {grow}"
        );
    }
}

/// The page census and the growth figures follow a known value that shrinks. Over three pages, page 0 takes four
/// intervals of one key and page 1 one interval of each of two keys, so page 0 is the largest. A fifth interval of
/// page 0's key, past the tenure's bound of four, replaces the key's intervals with their hull, and the largest
/// falls to page 1's two entries. A third entry on page 1 that the store rejects for size leaves page 1 saturated
/// and empty, and the largest falls to page 0's one entry beside one saturated page. A census whose largest only
/// rises fails at the hull.
#[test]
fn the_page_census_follows_a_page_that_shrinks() {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Growth, Interval, PageCensus, key_on, page_len};
    let at = |version| Interval::new(CacheVersion(version), CacheVersion(version)).unwrap();
    let record = record_of(3);
    let key = |page: u16, nth: usize| key_on(page, record.pages, nth);
    let store = seeded_with(record);
    let session = session_at(record.generation.get(), 0);
    let mut client = client(&store);
    let mut fencing =
        Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).unwrap();
    let mut figures = |fencing: &mut Fencing,
                       entries: &[([u8; 32], Interval)],
                       (saturated, largest, pairs): (usize, usize, usize)| {
        assert_eq!(fencing.cover_page(&mut client, entries), Ok(Progress::Done));
        assert_eq!(
            fencing.census(),
            Some(PageCensus {
                saturated,
                pages: 3,
                largest: page_len(largest),
                capacity: record.page_cap.get() as usize,
            }),
            "after {entries:?}"
        );
        assert_eq!(
            fencing.growth(),
            Growth {
                saturated_pages: saturated,
                largest_page_bytes: page_len(largest),
                pairs,
                held_saturated_pages: 0,
            },
            "after {entries:?}"
        );
    };
    let four = [1, 3, 5, 7].map(|version| (key(0, 0), at(version)));
    figures(&mut fencing, &four, (0, 4, 4));
    figures(
        &mut fencing,
        &[(key(1, 0), at(1)), (key(1, 1), at(1))],
        (0, 4, 6),
    );
    figures(&mut fencing, &[(key(0, 0), at(9))], (0, 2, 3));
    store.0.borrow_mut().limit = page_len(2);
    figures(&mut fencing, &[(key(1, 2), at(1))], (1, 1, 1));
}

type Sizes = Rc<RefCell<Vec<usize>>>;

struct Calls {
    store: Shared,
    reads: Sizes,
    writes: Sizes,
    dark: Key,
    unread: Rc<Cell<usize>>,
}

impl Calls {
    fn over(store: &Shared, dark: u16, unread: usize) -> (Self, Sizes, Sizes) {
        let (reads, writes) = (Sizes::default(), Sizes::default());
        let calls = Self {
            store: store.clone(),
            reads: Rc::clone(&reads),
            writes: Rc::clone(&writes),
            dark: Key::Page(shard(), dark),
            unread: Rc::new(Cell::new(unread)),
        };
        (calls, reads, writes)
    }

    fn answered(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        if *key == self.dark && self.unread.get() > 0 {
            self.unread.set(self.unread.get() - 1);
            return Err(Unavailable);
        }
        self.store.read(key)
    }
}

impl Store for Calls {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.reads.borrow_mut().push(1);
        self.answered(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.reads.borrow_mut().push(keys.len());
        keys.iter().map(|key| self.answered(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.writes.borrow_mut().push(1);
        self.store.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.writes.borrow_mut().push(writes.len());
        let store = &mut self.store;
        let written = writes.iter().map(|(key, write)| store.write(key, write));
        written.collect()
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

fn fenced_over(pages: u16, dark: u16, unread: usize) -> (Result<Held, FenceRefused>, Sizes, Sizes) {
    let record = record_of(pages);
    let store = seeded_with(record);
    let (counted, reads, writes) = Calls::over(&store, dark, unread);
    let mut client = Client::open(counted, MemLog::default()).unwrap();
    let session = session_at(record.generation.get(), 0);
    let (before_reads, before_writes) = (reads.borrow().len(), writes.borrow().len());
    let outcome = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS)
        .map(|fencing| held(&fencing));
    reads.borrow_mut().drain(..before_reads);
    writes.borrow_mut().drain(..before_writes);
    (outcome, reads, writes)
}

#[test]
fn a_fence_reaches_the_store_in_calls_of_sixteen_pages() {
    for (pages, calls) in [(64, 4), (256, 16), (1_024, 64)] {
        let (outcome, reads, writes) = fenced_over(pages, 0, 0);
        assert!(outcome.is_ok_and(|held| held.complete), "{pages} pages");
        assert_eq!(*reads.borrow(), vec![16; calls], "{pages} pages: the reads");
        assert_eq!(
            *writes.borrow(),
            vec![16; calls],
            "{pages} pages: the writes"
        );
    }
}

#[test]
fn a_fence_goes_on_within_a_budget_that_grows_with_its_pages_and_asks_a_fenced_page_nothing() {
    let (outcome, reads, writes) = fenced_over(64, 7, 5);
    assert!(outcome.is_ok_and(|held| held.complete));
    assert_eq!(*reads.borrow(), [16, 16, 16, 16, 1, 1, 1, 1, 1]);
    assert_eq!(*writes.borrow(), [16, 16, 16, 15, 1]);

    let (outcome, reads, writes) = fenced_over(64, 7, usize::MAX);
    assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 7 }));
    assert_eq!(reads.borrow().iter().sum::<usize>(), 64 + 12);
    assert_eq!(reads.borrow().len(), 4 + 12);
    assert_eq!(*writes.borrow(), [16, 16, 16, 15]);
}

#[test]
fn a_shard_is_created_only_with_a_page_count_whose_fence_pass_fits_its_span() {
    assert_eq!((FENCE_CALL_US, FENCE_SPAN_US), (100_000, 30_000_000));
    let most = NonZeroU16::new(2_400).unwrap();
    let over = NonZeroU16::new(2_401).unwrap();
    assert_eq!((fence_calls(most), fence_calls(over)), (300, 302));
    assert!(fence_fits(most) && !fence_fits(over));

    let requests = Requests::default();
    let counting = Counting {
        store: Shared::new(),
        requests: requests.clone(),
    };
    let mut creator = Client::open(counting, MemLog::default()).unwrap();
    let opened = requests.seen();
    let refused = creator.create_shard(record_of(2_401)).map(drop);
    assert_eq!(refused, Err(StoreError::Codec(CodecError::Field)));
    assert_eq!(requests.seen(), opened, "no request behind the refusal");
    let created = creator.create_shard(record_of(2_400)).map(drop);
    assert_eq!(created, Ok(()));
    assert_eq!(requests.seen(), (opened.0, opened.1 + 2_401));
}

#[test]
fn the_re_reads_of_a_page_job_reach_the_store_in_one_call() {
    use crate::storage::page_coverage::PageRequest;
    let record = record_of(4);
    let store = seeded_with(record);
    let (counted, reads, _) = Calls::over(&store, 0, 0);
    let mut client = Client::open(counted, MemLog::default()).unwrap();
    let before = reads.borrow().len();
    let requests = (0..4).map(|page| PageRequest::reread(shard(), page));
    let replies = PageRequest::run_all(requests.collect(), &mut client);
    let pages: Vec<u16> = replies.iter().map(|reply| reply.page()).collect();
    assert_eq!(pages, [0, 1, 2, 3]);
    assert_eq!(reads.borrow()[before..], [4]);
}

#[derive(Clone)]
struct Metered {
    store: Shared,
    now: Rc<Cell<u64>>,
    call_us: u64,
    units: u64,
    page: u64,
    most: usize,
    reserve: Rc<Cell<(u64, u64)>>,
    asked: Rc<Cell<usize>>,
    calls: Rc<Cell<usize>>,
    writes: Sizes,
    throttled: Rc<Cell<usize>>,
    waits: Sizes,
    dry_at: u64,
}

fn refilled(units: u64, (held, since): (u64, u64), at: u64, cost: u64) -> (u64, bool) {
    let held = (held + units * (at - since)).min(units * 1_000_000);
    (held, cost <= held)
}

impl Metered {
    fn over(store: &Shared, (units, page): (u64, u64), call_us: u64) -> Self {
        Self {
            store: store.clone(),
            now: Rc::default(),
            call_us,
            units,
            page,
            most: usize::MAX,
            reserve: Rc::new(Cell::new((units * 1_000_000, 0))),
            asked: Rc::default(),
            calls: Rc::default(),
            writes: Sizes::default(),
            throttled: Rc::default(),
            waits: Sizes::default(),
            dry_at: u64::MAX,
        }
    }

    fn call(&self, writes: Option<usize>) {
        self.now.set(self.now.get() + self.call_us);
        self.calls.set(self.calls.get() + 1);
        self.asked.set(0);
        if let Some(writes) = writes {
            self.writes.borrow_mut().push(writes);
        }
    }

    fn written(&mut self, key: &Key, write: &Write) -> Outcome {
        if !matches!(key, Key::Page(..)) {
            return self.store.write(key, write);
        }
        let (asked, at) = (self.asked.get(), self.now.get());
        self.asked.set(asked + 1);
        let cost = self.page * 1_000_000;
        let (held, covered) = refilled(self.units, self.reserve.get(), at, cost);
        if asked >= self.most || at >= self.dry_at || !covered {
            self.reserve.set((held, at));
            self.throttled.set(self.throttled.get() + 1);
            return Outcome::Throttled;
        }
        self.reserve.set((held - cost, at));
        self.store.write(key, write)
    }
}

impl Store for Metered {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.call(None);
        self.store.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.call(None);
        keys.iter().map(|key| self.store.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.call(Some(1));
        self.written(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.call(Some(writes.len()));
        let written = writes.iter().map(|(key, write)| self.written(key, write));
        written.collect()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.now.set(self.now.get() + us);
        if us > 0 {
            self.waits.borrow_mut().push(us as usize);
        }
        Some(self.now.get())
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Start {
    ended: bool,
    fenced: usize,
    calls: usize,
    sent: usize,
    throttled: usize,
    elapsed_us: u64,
}

fn started_at(pages: u16, table: (u64, u64), call_us: u64, starts: u32) -> Vec<Start> {
    started_dry(pages, table, call_us, starts, u64::MAX)
}

fn started_dry(
    pages: u16,
    table: (u64, u64),
    call_us: u64,
    starts: u32,
    dry_at: u64,
) -> Vec<Start> {
    const GAP_US: u64 = 60_000_000;
    let record = record_of(pages);
    let store = seeded_with(record);
    let metered = Metered {
        dry_at,
        ..Metered::over(&store, table, call_us)
    };
    let sent = |metered: &Metered| metered.writes.borrow().iter().sum::<usize>();
    let started = |start| {
        let session = session_at(record.generation.get(), start);
        let mut client = Client::open(metered.clone(), MemLog::default()).unwrap();
        let before = (
            metered.now.get(),
            metered.calls.get(),
            sent(&metered),
            metered.throttled.get(),
        );
        let ended =
            Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
        let fenced = (0..pages)
            .filter(|&page| crate::storage::store_tests::page(&store, page).fence == session.get());
        let start = Start {
            ended,
            fenced: fenced.count(),
            calls: metered.calls.get() - before.1,
            sent: sent(&metered) - before.2,
            throttled: metered.throttled.get() - before.3,
            elapsed_us: metered.now.get() - before.0,
        };
        metered.now.set(metered.now.get() + GAP_US);
        start
    };
    (0..starts).map(started).collect()
}

#[test]
fn a_fence_of_1024_pages_of_400_kb_ends_on_its_first_start_at_a_table_of_40000_write_units() {
    let start = started_at(1_024, (40_000, 400), 10_000, 1)[0];
    assert!(start.ended && start.fenced == 1_024, "{start:?}");
    let least = (1_024 * 400 - 40_000) * 1_000_000 / 40_000;
    let within = least..FENCE_SPAN_US / 2;
    assert!(within.contains(&start.elapsed_us), "{start:?}");
}

#[test]
fn a_fence_of_1024_pages_of_400_kb_at_a_table_of_4000_write_units_ends_fenced_past_its_span_on_each_start()
 {
    let units = 1_024 * 400 - 4_000;
    let least = units * 1_000_000 / 4_000;
    assert_eq!(least, 101_400_000);
    for start in started_at(1_024, (4_000, 400), 10_000, 2) {
        assert!(start.ended && start.fenced == 1_024, "{start:?}");
        let within = least..least + 2_000_000;
        assert!(within.contains(&start.elapsed_us), "{start:?}");
    }
}

#[test]
fn a_fence_whose_table_admits_no_write_from_50_s_on_is_refused_one_span_behind_its_last_fenced_page()
 {
    const DRY_US: u64 = 50_000_000;
    let start = started_dry(1_024, (4_000, 400), 10_000, 1, DRY_US)[0];
    assert!(!start.ended, "{start:?}");
    let reads_us = 1_024 / 16 * 10_000;
    let admitted = (4_000 * 1_000_000 + 4_000 * (DRY_US - reads_us)) / (400 * 1_000_000);
    assert_eq!(admitted, 503);
    assert!(
        (admitted - 2..=admitted).contains(&(start.fenced as u64)),
        "{start:?}"
    );
    let last = DRY_US - 500_000..=DRY_US;
    let ends = last.start() + FENCE_SPAN_US..=last.end() + FENCE_SPAN_US + 500_000;
    assert!(ends.contains(&start.elapsed_us), "{start:?}");
}

#[test]
fn a_fence_that_fences_five_pages_in_each_two_seconds_is_refused_at_600_s_with_2400_pages_to_fence()
{
    assert_eq!(FENCE_LIMIT_US, 600_000_000);
    let start = started_at(2_400, (1_000, 400), 10_000, 1)[0];
    assert!(!start.ended, "{start:?}");
    let reads_us = 2_400 / 16 * 10_000;
    let admitted = (1_000 * 1_000_000 + 1_000 * (FENCE_LIMIT_US - reads_us)) / (400 * 1_000_000);
    assert_eq!(admitted, 1_498);
    assert!(
        (admitted - 2..=admitted).contains(&(start.fenced as u64)),
        "{start:?}"
    );
    let ends = FENCE_LIMIT_US..FENCE_LIMIT_US + 500_000;
    assert!(ends.contains(&start.elapsed_us), "{start:?}");
}

#[test]
fn a_fence_with_no_write_throttled_goes_on_past_its_span_and_fences_a_page_whose_first_write_had_no_reply()
 {
    let most = NonZeroU16::new(2_400).unwrap();
    assert_eq!(fence_calls(most) * FENCE_CALL_US, FENCE_SPAN_US);
    let record = record_of(most.get());
    let store = seeded_with(record);
    let metered = Metered::over(&store, (1_000_000, 1), FENCE_CALL_US);
    let mut client = Client::open(metered.clone(), MemLog::default()).unwrap();
    let session = session_at(record.generation.get(), 0);
    let mut arms = vec![Arm::Pass; 2_400];
    arms.push(Arm::Unavailable);
    schedule(&store, &arms);
    let (from, before) = (metered.now.get(), metered.calls.get());
    let ended = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
    let (elapsed, calls) = (metered.now.get() - from, metered.calls.get() - before);
    let (throttled, waits) = (metered.throttled.get(), metered.waits.take());
    let commits = commits(&store, most.get());
    assert!(ended, "{calls} calls in {elapsed} us");
    assert_eq!((throttled, waits), (0, vec![]));
    assert_eq!(
        calls as u64,
        fence_calls(most) + 2,
        "page 0 is read and written again"
    );
    assert_eq!(elapsed, FENCE_SPAN_US + 2 * FENCE_CALL_US);
    assert_eq!(commits, vec![2; 2_400]);
}

fn fenced_with(
    pages: u16,
    most: usize,
    arms: &[Arm],
) -> (bool, Vec<usize>, Vec<usize>, Vec<usize>) {
    let record = record_of(pages);
    let store = seeded_with(record);
    let metered = Metered {
        most,
        ..Metered::over(&store, (1_000_000, 1), 10_000)
    };
    let mut client = Client::open(metered.clone(), MemLog::default()).unwrap();
    let session = session_at(record.generation.get(), 0);
    schedule(&store, arms);
    let ended = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
    let (writes, waits) = (metered.writes.take(), metered.waits.take());
    (ended, writes, waits, commits(&store, pages))
}

#[test]
fn a_fence_pass_behind_one_the_store_throttled_waits_and_carries_as_many_pages_as_that_one_committed()
 {
    let (ended, writes, waits, commits) = fenced_with(64, 1, &[]);
    assert!(ended);
    assert_eq!(writes[..9], [16, 16, 16, 16, 4, 1, 2, 1, 2], "{writes:?}");
    assert!(writes[5..].iter().all(|&pages| pages <= 2), "{writes:?}");
    let throttled = 2 + (writes.len() - 5) / 2;
    assert_eq!(waits, vec![FENCE_PACE_US as usize; throttled], "{writes:?}");
    assert_eq!(commits, vec![2; 64]);
}

#[test]
fn a_throttled_fence_write_fences_its_page_by_the_next_pass_at_a_store_with_a_clock_and_ends_the_fence_at_one_with_none()
 {
    for commit in [false, true] {
        let arms = [Arm::Pass, Arm::Throttled { commit }];
        let (ended, writes, waits, commits) = fenced_with(1, usize::MAX, &arms);
        assert!(ended, "commit {commit}");
        assert_eq!((writes, waits), (vec![1, 1], vec![FENCE_PACE_US as usize]));
        assert_eq!(commits, [2 + usize::from(commit)], "commit {commit}");

        let (outcome, _, commits) = fenced_under(1, &arms);
        assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 0 }));
        assert_eq!(commits, [1 + usize::from(commit)], "commit {commit}");
    }
}

#[test]
fn a_fence_pass_with_a_throttled_write_and_a_read_that_returned_no_value_waits_before_the_next_pass()
 {
    let arms = [
        Arm::Pass,
        Arm::Unavailable,
        Arm::Throttled { commit: false },
    ];
    let (ended, writes, waits, commits) = fenced_with(2, usize::MAX, &arms);
    assert!(ended);
    assert_eq!(
        (writes, waits),
        (vec![1, 1, 1], vec![FENCE_WAIT_US as usize])
    );
    assert_eq!(commits, [2, 2]);
}

/// Another client rewrites the page with the same value, advancing its commit.
fn fenced_behind_a_rewrite(
    clock: bool,
    arms: &[Arm],
) -> (
    Result<Held, FenceRefused>,
    Vec<usize>,
    Vec<usize>,
    Vec<usize>,
) {
    use crate::failover::records::CoveragePage;
    use crate::storage::store::Read;
    let record = record_of(1);
    let store = seeded_with(record);
    let mut other = client(&store);
    let read: Read<CoveragePage> = other.read(Key::Page(shard(), 0)).unwrap();
    let same = read.value().clone();
    other.replace(&read, same).unwrap();
    let session = session_at(record.generation.get(), 0);
    let metered = Metered::over(&store, (1_000_000, 1), 10_000);
    let outcome = match clock {
        true => {
            let mut client = Client::open(metered.clone(), MemLog::default()).unwrap();
            schedule(&store, arms);
            Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS)
        }
        false => {
            let mut client = client(&store);
            schedule(&store, arms);
            Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS)
        }
    };
    let outcome = outcome.map(|fencing| held(&fencing));
    let (writes, waits) = (metered.writes.take(), metered.waits.take());
    (outcome, writes, waits, commits(&store, 1))
}

#[test]
fn a_page_another_writer_takes_in_six_passes_is_fenced_by_the_seventh_at_a_store_with_a_clock_and_refused_at_one_with_none()
 {
    let arms = repeated(&[Arm::StaleRead, Arm::Pass], 6);
    let own = session_at(record_of(1).generation.get(), 0).get();
    let (outcome, writes, waits, commits) = fenced_behind_a_rewrite(true, &arms);
    assert_eq!(outcome, Ok(all_fenced(own, 1)));
    assert_eq!(
        (writes, waits),
        (vec![1; 7], vec![FENCE_PACE_US as usize; 6])
    );
    assert_eq!(commits, [3]);

    let (outcome, _, _, commits) = fenced_behind_a_rewrite(false, &arms);
    assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 0 }));
    assert_eq!(commits, [2]);
}

#[test]
fn a_page_another_writer_takes_in_every_pass_ends_the_fence_refused_one_span_behind_its_start() {
    let arms = repeated(&[Arm::StaleRead, Arm::Pass], 1_429);
    let (outcome, writes, waits, commits) = fenced_behind_a_rewrite(true, &arms);
    assert_eq!(outcome, Err(FenceRefused::Unresolved { page: 0 }));
    assert_eq!(
        (writes, waits),
        (vec![1; 1_429], vec![FENCE_PACE_US as usize; 1_429])
    );
    assert_eq!(1_429 * (2 * 10_000 + FENCE_PACE_US), FENCE_SPAN_US + 9_000);
    assert_eq!(commits, [2]);
}

#[test]
fn a_page_a_later_tenure_fenced_behind_the_read_ends_the_fence_at_its_next_read_behind_one_pause() {
    let record = record_of(1);
    let store = seeded_with(record);
    let generation = record.generation.get();
    let (session, later) = (session_at(generation, 0), session_at(generation, 1));
    Fencing::fenced(
        &mut client(&store),
        &record,
        &later,
        INTERVALS,
        FENCE_ROUNDS,
    )
    .unwrap();
    let metered = Metered::over(&store, (1_000_000, 1), 10_000);
    let mut client = Client::open(metered.clone(), MemLog::default()).unwrap();
    schedule(&store, &[Arm::StaleRead, Arm::Pass]);
    let outcome = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS)
        .map(|fencing| held(&fencing));
    let (writes, waits) = (metered.writes.take(), metered.waits.take());
    let commits = commits(&store, 1);
    drop((client, store));

    let newer = Withdraw::NewerFence {
        page: 0,
        fence: later.get(),
    };
    assert_eq!(outcome, Err(FenceRefused::Fence(newer)));
    assert_eq!((writes, waits), (vec![1], vec![FENCE_PACE_US as usize]));
    assert_eq!(commits, [2]);
}

#[test]
fn a_fence_beside_no_other_writer_takes_one_pass_and_no_pause() {
    let (ended, writes, waits, commits) = fenced_with(64, usize::MAX, &[]);
    assert!(ended);
    assert_eq!((writes, waits), (vec![16; 4], Vec::new()));
    assert_eq!(commits, vec![2; 64]);
}

#[test]
fn a_start_whose_table_throttles_every_page_write_sends_20018_store_calls_of_1_ms_or_2860_of_10_ms_and_ends_refused_at_its_span()
 {
    let first_pass = 2 * 430_u64.div_ceil(16);
    assert_eq!(first_pass, 54);
    for (call_us, passes) in [(1_000, 9_982), (10_000, 1_403)] {
        let waited_first = first_pass * call_us + FENCE_PACE_US;
        let pass_us = 2 * call_us + FENCE_PACE_US;
        assert_eq!((FENCE_SPAN_US - waited_first).div_ceil(pass_us), passes);
        let start = started_dry(430, (11_429, 301), call_us, 1, 0)[0];
        let expected = Start {
            ended: false,
            fenced: 0,
            calls: (first_pass + 2 * passes) as usize,
            sent: 430 + passes as usize,
            throttled: 430 + passes as usize,
            elapsed_us: waited_first + passes * pass_us,
        };
        assert_eq!(start, expected, "calls of {call_us} us");
    }
    assert_eq!((54 + 2 * 9_982, 54 + 2 * 1_403), (20_018, 2_860));
}

#[test]
fn a_start_alone_on_a_table_under_its_ask_ends_no_later_than_it_did_behind_waits_of_100_ms_and_waits_at_most_1_ms_a_pass()
 {
    const WAITED_US: u64 = 10_660_000;
    let start = started_at(430, (11_429, 301), 10_000, 1)[0];
    let least = (430 * 301 - 11_429) * 1_000_000 / 11_429;
    assert_eq!(least, 10_324_700);
    assert!(start.ended && start.fenced == 430, "{start:?}");
    assert!((least..=WAITED_US).contains(&start.elapsed_us), "{start:?}");
    let waited = start.elapsed_us - start.calls as u64 * 10_000;
    assert!(
        waited <= start.calls as u64 / 2 * FENCE_PACE_US,
        "{start:?}"
    );
}

const OFFER_US: u64 = 200_000;

const PURGING_VIEW_US: u64 = 1_000_000;

struct Purging {
    table: Metered,
    owners: Vec<(u64, u64)>,
    draws: SplitMix64,
}

impl Purging {
    fn beside(table: Metered, owners: u64, seed: u64) -> Self {
        Self {
            table,
            owners: (0..owners)
                .map(|owner| (0, owner * OFFER_US / owners))
                .collect(),
            draws: SplitMix64::new(seed),
        }
    }

    fn asked(&mut self, until: u64) {
        let count = self.owners.len() as u64;
        while let Some(owner) = (0..self.owners.len()).min_by_key(|&owner| self.owners[owner].1)
            && self.owners[owner].1 <= until
        {
            let (acknowledged, at) = self.owners[owner];
            let call = 7_000 + self.draws.below(6_001);
            let offered = owner as u64 * OFFER_US / count + acknowledged * OFFER_US;
            if at < offered {
                self.owners[owner].1 = offered + call;
                continue;
            }
            let cost = self.table.page * 1_000_000;
            let (held, covered) = refilled(self.table.units, self.table.reserve.get(), at, cost);
            let taken = if covered { cost } else { 0 };
            self.table.reserve.set((held - taken, at));
            self.owners[owner] = match covered {
                true => (acknowledged + 1, at + call),
                false => (acknowledged, at + PURGING_VIEW_US / 32 + call),
            };
        }
    }
}

impl Store for Purging {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.table.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.table.read_all(keys)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.write_all(&[(*key, write.clone())]).remove(0)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.asked(self.table.now.get() + self.table.call_us);
        self.table.write_all(writes)
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.table.pause(us)
    }

    fn namespace(&self) -> Namespace {
        self.table.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.table.request_us()
    }
}

#[test]
fn a_start_beside_eight_owners_that_ask_a_refused_page_again_a_thirty_second_of_a_view_period_later_ends_inside_the_time_a_ninth_of_the_table_covers_its_pages()
 {
    const BEGUN_US: u64 = 60_000_000;
    let record = record_of(430);
    let store = seeded_with(record);
    let table = Metered::over(&store, (11_429, 301), 10_000);
    let purging = Purging::beside(table.clone(), 8, 1);
    let mut client = Client::open(purging, MemLog::default()).unwrap();
    let session = session_at(record.generation.get(), 0);
    table.now.set(BEGUN_US);
    let before = table.calls.get();
    let ended = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
    let (elapsed, calls) = (table.now.get() - BEGUN_US, table.calls.get() - before);
    let waits = table.waits.take();
    let ninth = 430 * 301 * 9 * 1_000_000 / 11_429;
    assert_eq!(ninth, 101_922_302);
    assert!(ended, "{calls} calls in {elapsed} us");
    assert!(elapsed < ninth, "{calls} calls in {elapsed} us");
    assert_eq!(waits, vec![FENCE_PACE_US as usize; waits.len()]);
    assert_eq!(
        elapsed,
        calls as u64 * 10_000 + waits.len() as u64 * FENCE_PACE_US
    );
}

const WIDE_CALL_US: u64 = 10_000;

/// One call as [`Wide`] shows it to its [`Rule`]: a read call or a write call, the double's clock as the call
/// begins, the calls of its kind that ran before it, and its pages in the call's order.
struct Asked<'a> {
    write: bool,
    now: u64,
    earlier: usize,
    pages: &'a [u16],
}

/// What [`Wide`] answers for one page of a call.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Say {
    /// The table is asked.
    Table,
    /// A read returns no value; a write is throttled and commits nothing.
    Held,
    /// A write's outcome is unknown and nothing commits; a read returns no value.
    Lost,
    /// Another writer rewrites the page ahead of a write, so the table refuses the write on its condition; a read
    /// is the table's.
    Taken,
    /// A write is throttled though the table commits it; a read is the table's.
    Kept,
}

/// Another writer takes the page of `key`, which raises the page's version. A page of format 2 is written again
/// with the bytes it holds. A page of format 1 is stored as the fence of the generation's first start stores an
/// empty one: empty, in format 2 and under that start's session.
fn rewritten(store: &Shared, key: &Key) {
    let held = store.clone().read(key).unwrap().expect("a stored page");
    let value = match held.value[4..6] == 1u16.to_be_bytes() {
        true => {
            let first = session_at(record().generation.get(), 0).get();
            crate::storage::store_tests::stored_page(2, first, false, &[])
        }
        false => held.value,
    };
    let expect = held.version;
    let taken = store.clone().write(key, &Write::Exact { expect, value });
    assert!(matches!(taken, Outcome::Committed(_)), "{taken:?}");
}

/// A history's store: for each page of a call, what [`Wide`] answers in the table's place.
type Rule = Rc<dyn Fn(Asked) -> Vec<Say>>;

#[derive(Clone)]
struct Wide {
    store: Shared,
    width: usize,
    now: Rc<Cell<u64>>,
    reads: Sizes,
    writes: Sizes,
    waits: Sizes,
    release: Rc<Cell<bool>>,
    read_rate: u64,
    call_bytes: usize,
    reserve: Rc<Cell<(u64, u64)>>,
    /// The store throttles every write call of more than one page, committing none of them, and takes a call of one.
    single: bool,
    /// For each write call, the pages read by the read calls that last ran ahead of it.
    ahead: Sizes,
    /// The pages read since the last write call or wait, and whether one has run since the last read call.
    since: Rc<Cell<(usize, bool)>>,
    /// The microseconds one call takes.
    call_us: u64,
    rule: Option<Rule>,
    /// The double's clock as each read call began.
    read_at: Rc<RefCell<Vec<u64>>>,
}

impl Wide {
    fn over(store: &Shared, width: usize, seed: u64) -> Self {
        store.0.borrow_mut().shuffled = Some(SplitMix64::new(seed));
        Self {
            store: store.clone(),
            width,
            now: Rc::default(),
            reads: Sizes::default(),
            writes: Sizes::default(),
            waits: Sizes::default(),
            release: Rc::default(),
            read_rate: 0,
            call_bytes: usize::MAX,
            reserve: Rc::default(),
            single: false,
            ahead: Sizes::default(),
            since: Rc::default(),
            call_us: WIDE_CALL_US,
            rule: None,
            read_at: Rc::default(),
        }
    }

    /// A double over `store` at sixteen pages a call whose answers follow `rule`.
    fn ruled(store: &Shared, rule: impl Fn(Asked) -> Vec<Say> + 'static) -> Self {
        Self {
            rule: Some(Rc::new(rule)),
            ..Self::over(store, 16, 5)
        }
    }

    fn called(&self, sizes: &Sizes, size: usize) {
        self.now.set(self.now.get() + self.call_us);
        sizes.borrow_mut().push(size);
    }

    /// The rule's answers for a call of `keys`, `None` where the double has no rule. Call it ahead of
    /// [`Wide::called`], which counts the call.
    fn said<'a>(&self, write: bool, keys: impl Iterator<Item = &'a Key>) -> Option<Vec<Say>> {
        let rule = self.rule.as_ref()?;
        let pages: Vec<u16> = keys
            .map(|key| match key {
                Key::Page(_, page) => *page,
                other => panic!("a rule answers page calls alone: {other:?}"),
            })
            .collect();
        let earlier = match write {
            true => self.writes.borrow().len(),
            false => self.reads.borrow().len(),
        };
        let said = rule(Asked {
            write,
            now: self.now.get(),
            earlier,
            pages: &pages,
        });
        assert_eq!(said.len(), pages.len(), "a rule answers each page");
        Some(said)
    }

    fn read_of(&self, read: &[Result<Option<Item>, Unavailable>]) {
        let since = match self.since.get() {
            (_, true) => 0,
            (since, false) => since,
        };
        let answered = read.iter().filter(|read| read.is_ok()).count();
        self.since.set((since + answered, false));
    }

    fn wrote(&self) {
        let (since, _) = self.since.get();
        self.since.set((since, true));
        self.ahead.borrow_mut().push(since);
    }

    fn admitted(&self, asked: usize) -> usize {
        if self.read_rate == 0 {
            return asked;
        }
        let ((held, since), now) = (self.reserve.get(), self.now.get());
        let held = (held + self.read_rate * (now - since)).min(self.read_rate * 1_000_000);
        let admitted = asked.min((held / 1_000_000) as usize);
        self.reserve.set((held - admitted as u64 * 1_000_000, now));
        admitted
    }
}

impl Store for Wide {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.called(&self.reads, 1);
        let read = self.store.read(key);
        self.read_of(std::slice::from_ref(&read));
        read
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        let said = self.said(false, keys.iter());
        self.read_at.borrow_mut().push(self.now.get());
        self.called(&self.reads, keys.len());
        let read = match said {
            None => {
                let mut read = self.store.read_all(&keys[..self.admitted(keys.len())]);
                read.resize_with(keys.len(), || Err(Unavailable));
                read
            }
            Some(said) => {
                let asked = keys
                    .iter()
                    .zip(&said)
                    .filter(|(_, say)| matches!(say, Say::Table | Say::Taken | Say::Kept));
                let asked: Vec<Key> = asked.map(|(key, _)| *key).collect();
                let mut answers = self.store.read_all(&asked).into_iter();
                (said.iter())
                    .map(|say| match say {
                        Say::Table | Say::Taken | Say::Kept => {
                            answers.next().expect("the table answers each key")
                        }
                        Say::Held | Say::Lost => Err(Unavailable),
                    })
                    .collect()
            }
        };
        self.read_of(&read);
        read
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.called(&self.writes, 1);
        self.wrote();
        self.store.write(key, write)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        if self.release.replace(false) {
            self.store.release();
        }
        let said = self.said(true, writes.iter().map(|(key, _)| key));
        self.called(&self.writes, writes.len());
        self.wrote();
        if self.single && writes.len() > 1 {
            return vec![Outcome::Throttled; writes.len()];
        }
        let Some(said) = said else {
            return self.store.write_all(writes);
        };
        for ((key, _), _) in (writes.iter().zip(&said)).filter(|(_, say)| **say == Say::Taken) {
            rewritten(&self.store, key);
        }
        let asked = writes
            .iter()
            .zip(&said)
            .filter(|(_, say)| matches!(say, Say::Table | Say::Taken | Say::Kept));
        let asked: Vec<(Key, Write)> = asked.map(|(write, _)| write.clone()).collect();
        let mut answers = match asked.is_empty() {
            true => Vec::new().into_iter(),
            false => self.store.write_all(&asked).into_iter(),
        };
        (said.iter())
            .map(|say| match say {
                Say::Table | Say::Taken => answers.next().expect("the table answers each write"),
                Say::Kept => {
                    let kept = answers.next().expect("the table answers each write");
                    assert!(matches!(kept, Outcome::Committed(_)), "{kept:?}");
                    Outcome::Throttled
                }
                Say::Held => Outcome::Throttled,
                Say::Lost => Outcome::Unknown,
            })
            .collect()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.now.set(self.now.get() + us);
        if us > 0 {
            self.waits.borrow_mut().push(us as usize);
            // The fence waits between a pass that sent no write and the next, so a wait ends the reads of a pass.
            self.since.set((0, false));
        }
        Some(self.now.get())
    }

    fn at_once(&self) -> usize {
        self.width
    }

    fn call_bytes(&self) -> usize {
        self.call_bytes
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

struct Run {
    fenced: Result<Fencing, FenceRefused>,
    session: u64,
    reads: Vec<usize>,
    writes: Vec<usize>,
    waits: Vec<usize>,
    elapsed_us: u64,
    fences: Vec<u64>,
    /// For each write call, the pages read by the read calls that last ran ahead of it.
    ahead: Vec<usize>,
    /// The double's clock as each read call began.
    read_at: Vec<u64>,
}

impl Run {
    fn held(&self) -> Result<Held, FenceRefused> {
        self.fenced.as_ref().map(held).map_err(|&refused| refused)
    }

    fn under(&self, session: u64) -> Vec<u16> {
        let pages = (0..).zip(&self.fences);
        pages
            .filter(|&(_, &fence)| fence == session)
            .map(|(page, _)| page)
            .collect()
    }
}

fn started_wide(
    store: &Shared,
    record: &ShardRecord,
    start: u32,
    (width, seed): (usize, u64),
    release: bool,
) -> Run {
    let wide = Wide::over(store, width, seed);
    wide.release.set(release);
    started_over(wide, record, start)
}

fn started_over(wide: Wide, record: &ShardRecord, start: u32) -> Run {
    let store = &wide.store;
    let session = session_at(record.generation.get(), start);
    let mut client = Client::open(wide.clone(), MemLog::default()).unwrap();
    let fenced = Fencing::fenced(&mut client, record, &session, INTERVALS, FENCE_ROUNDS);
    let fences: Vec<u64> = (0..record.pages.get())
        .map(|page| crate::storage::store_tests::page(store, page).fence)
        .collect();
    let serves = (fenced.as_ref()).is_ok_and(|fencing| fencing.coverage().is_some());
    assert!(
        !serves || fences.iter().all(|&fence| fence == session.get()),
        "a start that holds its coverage left a stored page under another fence: {fences:?}"
    );
    Run {
        fenced,
        session: session.get(),
        reads: wide.reads.take(),
        writes: wide.writes.take(),
        waits: wide.waits.take(),
        elapsed_us: wide.now.get(),
        fences,
        ahead: wide.ahead.take(),
        read_at: wide.read_at.take(),
    }
}

#[test]
fn a_fence_reaches_its_store_class_in_calls_of_the_requests_the_class_holds_in_flight() {
    let rows: [(u16, usize, Vec<usize>, u64); 5] = [
        (64, 16, vec![16; 4], 80_000),
        (64, 64, vec![64], 20_000),
        (100, 64, vec![64, 36], 40_000),
        (1_024, 16, vec![16; 64], 1_280_000),
        (1_024, 64, vec![64; 16], 320_000),
    ];
    for (pages, width, calls, elapsed_us) in rows {
        for seed in [1, 2] {
            let record = record_of(pages);
            let store = seeded_with(record);
            let run = started_wide(&store, &record, 0, (width, seed), false);
            let row = format!("{pages} pages at {width}, seed {seed}");
            assert_eq!(
                run.held(),
                Ok(all_fenced(run.session, pages.into())),
                "{row}"
            );
            assert_eq!((&run.reads, &run.writes), (&calls, &calls), "{row}");
            assert_eq!(run.elapsed_us, elapsed_us, "{row}");
            assert_eq!(commits(&store, pages), vec![2; pages.into()], "{row}");
            assert_eq!(run.waits, Vec::<usize>::new(), "{row}");
        }
    }
}

/// A store of one empty page for each of `formats`, each committed once in the format it names.
fn blank_in(formats: &[u16]) -> Shared {
    let store = Shared::new();
    for (page, &format) in (0..).zip(formats) {
        let blank = crate::storage::store_tests::stored_page(format, 0, false, &[]);
        let created = store
            .clone()
            .write(&Key::Page(shard(), page), &Write::Create(blank));
        assert!(matches!(created, Outcome::Committed(_)), "{created:?}");
    }
    store
}

/// A store of `pages` empty pages in format 1, each committed once, as a build of that format created them.
fn blank_in_format_1(pages: u16) -> Shared {
    blank_in(&vec![1; usize::from(pages)])
}

/// A start over the shard's first `pages` pages at a double of sixteen pages a call that answers by `rule`.
fn started_ruled(store: &Shared, pages: u16, rule: impl Fn(Asked) -> Vec<Say> + 'static) -> Run {
    started_over(Wide::ruled(store, rule), &record_of(pages), 0)
}

/// The sizes of the store calls that carry `pages` pages at sixteen a call.
fn in_sixteens(pages: usize) -> Vec<usize> {
    let mut calls = vec![16; pages / 16];
    calls.extend(Some(pages % 16).filter(|&rest| rest > 0));
    calls
}

/// A start over a shard of four empty format-1 pages, one of which reads no value in each of the first two passes.
/// Each pass reads all four pages and the first two write nothing, since the page that was not read could still refuse
/// the shard; the third reads every page and fences them all. A loop that carried fewer pages behind an unread one, as
/// it does over format-2 pages, would read one page next, and no pass over part of such a shard can write.
#[test]
fn a_start_over_format_1_pages_reads_every_page_again_behind_one_that_was_not_read() {
    let record = record_of(4);
    let store = blank_in_format_1(4);
    let unread = [Arm::Pass, Arm::Pass, Arm::Unavailable, Arm::Pass];
    schedule(&store, &repeated(&unread, 2));
    let run = started_wide(&store, &record, 0, (16, 5), false);
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    assert_eq!((run.reads, run.writes), (vec![4; 3], vec![4]));
    // The write call's own pass read four pages; the reads of the two held passes are not counted to it.
    assert_eq!(run.ahead, [4]);
    assert_eq!(run.waits, [FENCE_WAIT_US as usize; 2]);
    assert_eq!(commits(&store, 4), [2; 4]);
}

/// A start over a shard of four empty format-1 pages whose store throttles the four page writes of the first pass.
/// None of them answered, so the loop narrows to one page, as it does behind throttled writes over format-2 pages,
/// and over this shard the one page is the width of the next pass's writes alone: that pass reads all four pages
/// and fences the first, and the passes behind it read the pages that are left and fence two and one as the width
/// doubles. A loop that read one page behind the throttled writes would write nothing for it, since the three
/// others were not read, and a loop that then carried every page again would send the wide call the store
/// throttled.
#[test]
fn a_start_over_format_1_pages_reads_every_unfenced_page_and_writes_one_behind_throttled_writes() {
    let record = record_of(4);
    let store = blank_in_format_1(4);
    let throttled = Arm::Throttled { commit: false };
    schedule(&store, &[Arm::Pass; 4]);
    schedule(&store, &[throttled; 4]);
    let run = started_wide(&store, &record, 0, (16, 5), false);
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    assert_eq!(
        (run.reads, run.writes),
        (vec![4, 4, 3, 1], vec![4, 1, 2, 1])
    );
    assert_eq!(run.ahead, [4, 4, 3, 1]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize]);
    assert_eq!(commits(&store, 4), [2; 4]);
}

/// A start over a shard of forty empty format-1 pages at a store that throttles every write call of more than one
/// page and takes a call of one. The first pass reads all forty and sends them all, and each write is throttled.
/// Every pass behind it reads each unfenced page again and sends the first one or two of them: one commits and two
/// are throttled, as the width narrows to one and doubles. The start ends fenced inside the time it waits for a
/// page, with every page stored in format 2 under its session. No write call left a pass that had not read every
/// page then unfenced (PLACEMENT), and no pass is charged to the start's store calls, of which it makes many times
/// what `FENCE_ROUNDS` passes of the shard hold. A loop with one width for a pass's reads and its writes carries one
/// page behind the throttled call, writes nothing for it, carries all forty again, and repeats that pair until
/// thirty seconds have passed with no page gained.
#[test]
fn a_start_over_format_1_pages_at_a_store_that_takes_single_writes_alone_narrows_its_writes_and_ends_fenced()
 {
    const PAGES: u16 = 40;
    let record = record_of(PAGES);
    let store = blank_in_format_1(PAGES);
    let wide = Wide {
        single: true,
        ..Wide::over(&store, 16, 5)
    };
    let run = started_over(wide, &record, 0);
    let formats: Vec<PageFormat> = (0..PAGES)
        .map(|page| crate::storage::store_tests::page(&store, page).format)
        .collect();
    // The first pass's three calls, then a call of one and a call of two for each page but the last two, which
    // each leave in a call of one.
    let mut writes = vec![16, 16, 8];
    writes.extend([1, 2].repeat(usize::from(PAGES) - 2));
    writes.extend([1, 1]);
    assert_eq!(run.held(), Ok(all_fenced(run.session, PAGES.into())));
    assert_eq!(formats, vec![PageFormat::Hashed; PAGES.into()]);
    assert_eq!(commits(&store, PAGES), vec![2; PAGES.into()]);
    assert_eq!(run.writes, writes);
    let mut unfenced = usize::from(PAGES);
    for (&call, &read) in run.writes.iter().zip(&run.ahead) {
        assert_eq!(read, unfenced, "a write call of {call} behind {read} reads");
        unfenced -= usize::from(call == 1);
    }
    assert_eq!(run.ahead.len(), run.writes.len());
    let calls = (run.reads.len() + run.writes.len()) as u64;
    let paid = FENCE_ROUNDS as u64 * fence_calls(record.pages);
    assert!(calls > 8 * paid, "{calls} calls against {paid}");
    assert!(run.elapsed_us < FENCE_SPAN_US, "{} us", run.elapsed_us);
    // One pace behind the first pass and one behind each of the 38 throttled calls of two pages; a pass whose one
    // write committed is followed at once.
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 39]);
}

/// A start at a store with no clock over a shard of four empty format-1 pages, one of which reads no value in the
/// first passes. A pass that did not read every page writes nothing (PLACEMENT); with no clock to bound the start,
/// each such pass spends one round of the start's store calls and the start goes again. So the start ends fenced
/// where the page is read inside `FENCE_ROUNDS` passes, and ends unresolved with no page written where it is not.
/// A loop that counted the held pass as it does under a clock, as a pass to wait behind, would end unresolved at
/// the first one, since a store with no clock has no wait.
#[test]
fn a_start_with_no_clock_behind_a_held_format_1_pass_spends_a_round_and_goes_again() {
    let record = record_of(4);
    let session = session_at(record.generation.get(), 0);
    let unread = [Arm::Pass, Arm::Pass, Arm::Unavailable, Arm::Pass];
    let rows = [
        (1, Ok(all_fenced(session.get(), 4)), [2; 4]),
        (FENCE_ROUNDS - 1, Ok(all_fenced(session.get(), 4)), [2; 4]),
        (
            FENCE_ROUNDS,
            Err(FenceRefused::Unresolved { page: 0 }),
            [1; 4],
        ),
    ];
    for (held_passes, expected, committed) in rows {
        let store = blank_in_format_1(4);
        schedule(&store, &repeated(&unread, held_passes));
        let mut client = client(&store);
        assert_eq!(client.pause(0), None, "the store has no clock");
        let outcome = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS)
            .map(|fencing| held(&fencing));
        assert_eq!(outcome, expected, "{held_passes} held passes");
        assert_eq!(commits(&store, 4), committed, "{held_passes} held passes");
    }
}

/// A start over a shard of four empty format-1 pages, one of which reads no value in every pass, to the end of the
/// time a start waits for a page. Each pass reads all four pages and writes nothing, and none is charged to the
/// start's store calls: the start goes on far past the passes those calls would pay for, and ends when thirty
/// seconds have passed with no page gained, unresolved at the lowest unfenced page, with every page as it was
/// created. The reads of two passes do not add up, so a store that never answers every page in one pass holds such
/// a start to that end (PLACEMENT). A hold that gave way when the time ran out, or at any pass, would store a part
/// of the shard in format 2 beside a page that can still refuse it, and a start that charged each held pass would
/// end behind `FENCE_ROUNDS` passes.
#[test]
fn a_start_over_format_1_pages_with_a_page_unread_in_every_pass_writes_none_and_ends_unresolved() {
    let record = record_of(4);
    let store = blank_in_format_1(4);
    let unread = [Arm::Pass, Arm::Pass, Arm::Unavailable, Arm::Pass];
    schedule(&store, &repeated(&unread, 400));
    let run = started_wide(&store, &record, 0, (16, 5), false);
    assert_eq!(run.held(), Err(FenceRefused::Unresolved { page: 0 }));
    assert_eq!(run.writes, Vec::<usize>::new());
    assert_eq!(commits(&store, 4), [1; 4]);
    let passes = run.reads.len();
    assert_eq!(run.reads, vec![4; passes]);
    assert!(passes > 8 * FENCE_ROUNDS, "{passes} passes");
    assert!(
        run.waits.iter().all(|&wait| wait == FENCE_WAIT_US as usize),
        "{:?}",
        run.waits
    );
    assert!(run.elapsed_us >= FENCE_SPAN_US, "{} us", run.elapsed_us);
    // The start ends at the first wait behind which the span has passed with no page gained: each pass moves the
    // store double's clock by one call and one wait.
    let end = FENCE_SPAN_US + FENCE_WAIT_US + WIDE_CALL_US;
    assert!(run.elapsed_us < end, "{} us", run.elapsed_us);
}

/// A start over four empty pages of which page 0 alone stands in format 1. The first pass reads all four and its one
/// write call commits page 0 and throttles the three others; from then on the store answers no read call of more
/// than two keys. The pass that fenced page 0 read every unfenced page and left none of format 1, so the passes
/// carry by the page limit again: one page, which commits, then two. A loop whose whole read stands once a pass
/// has read a format-1 page asks the three unfenced pages in every pass, is answered none, and ends unresolved at
/// page 1 when the span has passed.
#[test]
fn a_start_that_fenced_the_last_format_1_page_of_its_shard_carries_by_its_page_limit_again() {
    let store = blank_in(&[1, 2, 2, 2]);
    let run = started_ruled(&store, 4, |asked| {
        let narrow = !asked.write && asked.earlier > 0 && asked.pages.len() > 2;
        let pages = asked.pages.iter();
        pages
            .map(|&page| match asked.write {
                true if asked.earlier == 0 && page != 0 => Say::Held,
                false if narrow => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    assert_eq!((run.reads, run.writes), (vec![4, 1, 2], vec![4, 1, 2]));
    assert_eq!(run.ahead, [4, 1, 2]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize]);
    assert_eq!(run.elapsed_us, 6 * WIDE_CALL_US + FENCE_PACE_US);
    assert_eq!(commits(&store, 4), [2; 4]);
}

/// A start over four empty format-1 pages whose first four reads return no value. Failed reads narrow the page
/// limit to one, so the second pass reads page 0 alone and is held by the three pages it did not read. No write of
/// the start was held, so the pass behind it, which reads all four, offers all four and ends the fence; page 3,
/// which reads no value from then on, is never asked again. A loop that kept the limit of the failed reads as the
/// width of its writes would write page 0 alone and end unresolved at page 1, held by page 3 until the span has
/// passed.
#[test]
fn a_start_whose_first_reads_fail_offers_every_format_1_page_it_read_at_its_first_write() {
    let store = blank_in_format_1(4);
    let run = started_ruled(&store, 4, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier) {
                (false, 0) => Say::Held,
                (false, 3..) if page == 3 => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    assert_eq!((run.reads, run.writes), (vec![4, 1, 4], vec![4]));
    assert_eq!(run.ahead, [4]);
    assert_eq!(run.waits, [FENCE_WAIT_US as usize, FENCE_PACE_US as usize]);
    assert_eq!(
        run.elapsed_us,
        4 * WIDE_CALL_US + FENCE_WAIT_US + FENCE_PACE_US
    );
    assert_eq!(commits(&store, 4), [2; 4]);
}

/// The rule of a store that commits the first page of each write call and throttles the others, behind `whole`
/// write calls that it throttles whole.
fn first_alone(whole: usize) -> impl Fn(Asked) -> Vec<Say> {
    move |asked| {
        let first = asked.pages.first().copied();
        let pages = asked.pages.iter();
        pages
            .map(|&page| match asked.write {
                true if asked.earlier < whole || Some(page) != first => Say::Held,
                _ => Say::Table,
            })
            .collect()
    }
}

/// A start over forty empty format-1 pages at a store that commits the first page of each write call and throttles
/// the others. Each pass reads every unfenced page, so it offers every page it read and fences one page a write
/// call: 40 unfenced pages, then 37, 34, 31, 29 and so on down to 15, and from there one page a pass, 26 passes and
/// 40 write calls in all. A loop that took the count of the writes a pass answered as the next width would offer
/// 40, 3, 1, 2, 1, 2 pages and so on, one page fenced for each read of the whole shard, in 38 passes.
#[test]
fn a_start_over_format_1_pages_at_a_store_that_commits_one_page_a_write_call_offers_every_page_it_read()
 {
    const PAGES: u16 = 40;
    let store = blank_in_format_1(PAGES);
    let run = started_ruled(&store, PAGES, first_alone(0));
    let unfenced = [
        40, 37, 34, 31, 29, 27, 25, 23, 21, 19, 17, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6, 5, 4, 3, 2,
        1,
    ];
    let calls: Vec<usize> = unfenced.into_iter().flat_map(in_sixteens).collect();
    assert_eq!(calls.len(), 40, "one page is fenced a write call");
    assert_eq!(run.held(), Ok(all_fenced(run.session, PAGES.into())));
    assert_eq!((&run.reads, &run.writes), (&calls, &calls));
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 25]);
    assert_eq!(run.elapsed_us, 80 * WIDE_CALL_US + 25 * FENCE_PACE_US);
    assert_eq!(commits(&store, PAGES), vec![2; PAGES.into()]);
}

/// The same store under a shard of 2,400 empty format-1 pages at a store class of 64 pages a call, at 30 ms a
/// call. A pass over `n` unfenced pages fences one page for each of its write calls, `n` divided by 64 and rounded
/// up, so the start sends 2,400 write calls and as many read calls and ends fenced in 144 seconds of calls. A loop
/// that took the answered count as the next width fences one page for each read of the whole shard from its third
/// pass on, some 38 read calls a page, and is refused at ten minutes.
#[test]
fn a_start_over_2400_format_1_pages_at_a_store_that_commits_one_page_a_write_call_ends_inside_its_limit()
 {
    const PAGES: u16 = 2_400;
    const CALL_US: u64 = 30_000;
    let store = blank_in_format_1(PAGES);
    let wide = Wide {
        width: 64,
        call_us: CALL_US,
        ..Wide::ruled(&store, first_alone(0))
    };
    let run = started_over(wide, &record_of(PAGES), 0);
    // The store's own arithmetic: each pass leaves the pages its write calls did not open.
    let (mut unfenced, mut passes) = (usize::from(PAGES), 0);
    while unfenced > 0 {
        unfenced -= unfenced.div_ceil(64);
        passes += 1;
    }
    assert_eq!(run.held(), Ok(all_fenced(run.session, PAGES.into())));
    assert_eq!((run.reads.len(), run.writes.len()), (2_400, 2_400));
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; passes - 1]);
    let waited = (passes - 1) as u64 * FENCE_PACE_US;
    assert_eq!(run.elapsed_us, 4_800 * CALL_US + waited);
    assert!(run.elapsed_us < FENCE_LIMIT_US / 4, "{} us", run.elapsed_us);
}

/// A start over forty empty format-1 pages whose first write calls are throttled whole, three calls of the first
/// pass, and whose store from then on commits the first page of each write call and throttles the others. None of
/// the first pass's writes answered, so the second pass offers one page, which commits, and the third two, of
/// which one commits. A held write beside one that answered returns the loop to every page it reads: 38 unfenced
/// pages, then 35, 32, 30 and so on down to 16, and one page a pass from 15, 29 passes in all. A loop that
/// narrowed to the answered count behind the third pass would go between one page and two and take 40 passes.
#[test]
fn a_start_whose_first_pass_is_throttled_whole_returns_to_every_page_once_a_call_commits_its_first_page()
 {
    const PAGES: u16 = 40;
    let store = blank_in_format_1(PAGES);
    let run = started_ruled(&store, PAGES, first_alone(3));
    let unfenced = [
        40, 40, 39, 38, 35, 32, 30, 28, 26, 24, 22, 20, 18, 16, 15, 14, 13, 12, 11, 10, 9, 8, 7, 6,
        5, 4, 3, 2, 1,
    ];
    let reads: Vec<usize> = unfenced.into_iter().flat_map(in_sixteens).collect();
    let mut writes = vec![16, 16, 8, 1, 2];
    writes.extend(unfenced[3..].iter().copied().flat_map(in_sixteens));
    assert_eq!(run.held(), Ok(all_fenced(run.session, PAGES.into())));
    assert_eq!((&run.reads, &run.writes), (&reads, &writes));
    // Every pass but the second, whose one write committed, and the last is followed by a pace.
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 27]);
    let calls = (reads.len() + writes.len()) as u64;
    assert_eq!(run.elapsed_us, calls * WIDE_CALL_US + 27 * FENCE_PACE_US);
    assert_eq!(commits(&store, PAGES), vec![2; PAGES.into()]);
}

/// A start over forty empty format-1 pages with the store calls of `FENCE_ROUNDS` passes, 24. The three write
/// calls of the first pass are throttled, which costs the start no call. The five write calls behind them, of 1,
/// 2, 4, 8 and 16 pages, end unknown with nothing committed, and each of those passes is charged its three read
/// calls and its one write call: four calls are left, and the width has doubled to 32. The calls left pay the
/// read of all forty pages and one write call, so the seventh pass writes sixteen pages, which commit, and the
/// eighth reads the 24 that are left in two calls and writes them in two. A loop that priced the seventh pass at
/// the doubled width, three read calls and two write calls, would end the start there with no page fenced.
#[test]
fn a_start_whose_store_calls_pay_its_read_and_one_write_call_writes_the_pages_of_that_call() {
    const PAGES: u16 = 40;
    let record = record_of(PAGES);
    assert_eq!(FENCE_ROUNDS as u64 * fence_calls(record.pages), 24);
    let store = blank_in_format_1(PAGES);
    let run = started_ruled(&store, PAGES, |asked| {
        let say = match (asked.write, asked.earlier) {
            (true, 0..3) => Say::Held,
            (true, 3..8) => Say::Lost,
            _ => Say::Table,
        };
        vec![say; asked.pages.len()]
    });
    let mut reads = [16, 16, 8].repeat(7);
    reads.extend([16, 8]);
    assert_eq!(run.held(), Ok(all_fenced(run.session, PAGES.into())));
    assert_eq!(run.reads, reads);
    assert_eq!(run.writes, [16, 16, 8, 1, 2, 4, 8, 16, 16, 16, 8]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize]);
    assert_eq!(commits(&store, PAGES), vec![2; PAGES.into()]);
}

/// A pass under the whole read is charged its read calls and the write calls it sent, which differ where the width
/// is narrow. A start over seventeen empty format-1 pages has sixteen store calls. Its first pass is throttled
/// whole and costs none. Each pass behind it reads the seventeen pages in two calls and sends one write call, of
/// 1, 2, 4, 8 and then 16 pages, and a pass whose writes end unknown with nothing committed is charged three.
/// Behind four such passes four calls are left: the sixth pass writes sixteen pages and the seventh the last one.
/// Behind five, one call is left, which pays no read of the shard, and the start ends unresolved with no page
/// written. A loop that charged a pass twice its read calls would spend all sixteen in four such passes and end
/// the first row unresolved.
#[test]
fn a_pass_under_the_whole_read_is_charged_its_read_calls_and_the_write_calls_it_sent() {
    const PAGES: u16 = 17;
    let record = record_of(PAGES);
    assert_eq!(FENCE_ROUNDS as u64 * fence_calls(record.pages), 16);
    for lost in [4, 5] {
        let store = blank_in_format_1(PAGES);
        let run = started_ruled(&store, PAGES, move |asked| {
            let say = match (asked.write, asked.earlier) {
                (true, 0..2) => Say::Held,
                (true, call) if call < 2 + lost => Say::Lost,
                _ => Say::Table,
            };
            vec![say; asked.pages.len()]
        });
        let mut reads = [16, 1].repeat(6);
        let mut writes = vec![16, 1, 1, 2, 4, 8, 16];
        let (held, committed) = match lost {
            4 => {
                reads.push(1);
                writes.push(1);
                (Ok(all_fenced(run.session, PAGES.into())), 2)
            }
            _ => (Err(FenceRefused::Unresolved { page: 0 }), 1),
        };
        assert_eq!(run.held(), held, "{lost} passes of unknown writes");
        assert_eq!((&run.reads, &run.writes), (&reads, &writes), "{lost}");
        assert_eq!(run.waits, [FENCE_PACE_US as usize], "{lost}");
        assert_eq!(
            commits(&store, PAGES),
            vec![committed; PAGES.into()],
            "{lost}"
        );
    }
}

/// A start under the whole read begins no pass at or behind `FENCE_LIMIT_US`. The shard holds 2,400 empty format-1
/// pages, a call takes 50 ms, and the store takes single writes alone until 599 s and every write from then on.
/// The first pass, 300 calls, is throttled whole. Each pair of passes behind it fences one page: a pass that reads
/// every unfenced page and commits one, followed at once, and one that reads them again and has its call of two
/// throttled, followed by a pace. The pairs take 302 calls each while 2,386 pages or more are unfenced, then 301,
/// fifteen of 300, 299, and 298 from the 33rd: the 39th begins at 585.939 s. Its first pass ends at 593.389 s, in
/// time; its second reads until 600.789 s and its call of two is taken, at 600.839 s, with 41 pages fenced. Nothing
/// was held, so the pass is followed at once, and the limit, which stands ahead of the next pass, ends the start
/// unresolved at page 41. A loop that went on as it does behind any pass with nothing held would double its width
/// through ten passes more, each a read of the whole shard, and return fenced thirteen seconds behind the limit
/// the host holds its progress window to.
///
/// The second row holds the same history over a shard whose pages 0 to 40 alone stand in format 1. The passes are
/// the same, since each writes the format-1 pages it read first, and the call of two at 600.789 s fences the last
/// two of them: that pass read every unfenced page and left none of format 1, so the whole read ends with it. It
/// began under the whole read and paid its price, so the limit is tested behind it all the same, and the start
/// ends unresolved at page 41. A loop that tested the limit only where the whole read still holds behind the
/// pass would carry on by its page limit through ten passes begun behind the limit.
#[test]
fn a_start_under_the_whole_read_begins_no_pass_behind_its_limit() {
    const PAGES: u16 = 2_400;
    const SINGLE_UNTIL_US: u64 = 599_000_000;
    let mut mixed = vec![2; usize::from(PAGES)];
    mixed[..41].fill(1);
    let rows = [
        ("every page in format 1", blank_in_format_1(PAGES)),
        ("pages 0 to 40 in format 1", blank_in(&mixed)),
    ];
    for (row, store) in rows {
        let single_until = |asked: Asked| {
            let held = asked.write && asked.pages.len() > 1 && asked.now < SINGLE_UNTIL_US;
            let say = match held {
                true => Say::Held,
                false => Say::Table,
            };
            vec![say; asked.pages.len()]
        };
        let wide = Wide {
            call_us: 50_000,
            ..Wide::ruled(&store, single_until)
        };
        let run = started_over(wide, &record_of(PAGES), 0);
        assert_eq!(
            run.held(),
            Err(FenceRefused::Unresolved { page: 41 }),
            "{row}"
        );
        assert_eq!(
            run.under(run.session),
            (0..41).collect::<Vec<u16>>(),
            "{row}"
        );
        assert_eq!(run.elapsed_us, 600_839_000, "{row}");
        // The last pass read 2,361 pages in 148 calls; its first read call is the instant it began.
        let began = run.read_at[run.read_at.len() - 148];
        assert_eq!(began, 593_389_000, "{row}");
        assert!(
            began < FENCE_LIMIT_US && run.elapsed_us >= FENCE_LIMIT_US,
            "{row}"
        );
        assert_eq!(run.writes.len(), 150 + 2 * 39, "{row}");
        assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 39], "{row}");
    }
}

/// A pass that its width cuts writes the format-1 pages it read ahead of the others. The shard holds five empty
/// pages, the last alone in format 1, at a store that takes single writes alone. The first pass reads five and its
/// call of five is throttled, so the width goes to one. The second reads five and writes page 4, which commits:
/// no format-1 page is left, and the passes carry by the page limit again, two pages, whose call is throttled, then
/// one, which commits. A pass that wrote the first page it read in page order would fence page 0 there and read
/// every unfenced page in each pass until page 4's turn: reads of 5, 5, 4, 4, 3, 3, 2, 2 and 1.
#[test]
fn a_pass_that_its_width_cuts_writes_the_format_1_pages_it_read_ahead_of_the_others() {
    let store = blank_in(&[2, 2, 2, 2, 1]);
    let wide = Wide {
        single: true,
        ..Wide::over(&store, 16, 5)
    };
    let run = started_over(wide, &record_of(5), 0);
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    assert_eq!(
        (run.reads, run.writes),
        (
            vec![5, 5, 2, 1, 2, 1, 2, 1, 1],
            vec![5, 1, 2, 1, 2, 1, 2, 1, 1]
        )
    );
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 4]);
    assert_eq!(commits(&store, 5), [2; 5]);
}

/// The whole read stands while a format-1 page that a pass read is unfenced, and ends at a pass that read every
/// unfenced page and left none. The shard holds five empty pages, page 0 alone in format 1, at a store that takes
/// single writes alone, and page 0 reads no value in the second pass. The first pass reads five and is throttled
/// whole. The second reads the four format-2 pages and fences page 1; it read no format-1 page and not every
/// unfenced page, so the third reads all four that are left and writes page 0, which ends the whole read: the
/// passes behind it carry two pages and one. Three loops read otherwise. One whose whole read never ends reads
/// three pages in the fourth pass. One that takes the whole read from the format of the last pass's reads, and one
/// that ends it at any pass that left no format-1 page it read, read one page in the third pass.
#[test]
fn the_whole_read_ends_only_at_a_pass_that_read_every_unfenced_page_and_left_none_of_format_1() {
    let store = blank_in(&[1, 2, 2, 2, 2]);
    let unread = |asked: Asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (false, 1, 0) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    };
    let wide = Wide {
        single: true,
        ..Wide::ruled(&store, unread)
    };
    let run = started_over(wide, &record_of(5), 0);
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    assert_eq!(
        (run.reads, run.writes),
        (vec![5, 5, 4, 2, 1, 2, 1, 1], vec![5, 1, 1, 2, 1, 2, 1, 1])
    );
    assert_eq!(run.ahead, [5, 4, 4, 2, 1, 2, 1, 1]);
    let (pace, wait) = (FENCE_PACE_US as usize, FENCE_WAIT_US as usize);
    assert_eq!(run.waits, [pace, wait, pace, pace]);
    assert_eq!(commits(&store, 5), [2; 5]);
}

/// A narrowed width and the hold together. The first pass over four empty format-1 pages is throttled whole, so
/// the width goes to one. In the second pass page 3 reads no value: the three pages that were read fill the width,
/// and the pass writes nothing, since page 3 can still refuse the shard, and leaves the width at one. The third
/// pass reads all four and writes one, and the passes behind it write two and one. A loop that let a narrow write
/// go out beside the unread page would send a write call in the second pass, and one that carried every page
/// again behind the held pass would send a call of four in the third.
#[test]
fn a_held_pass_behind_throttled_writes_writes_nothing_and_leaves_the_width_narrow() {
    let store = blank_in_format_1(4);
    let run = started_ruled(&store, 4, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier) {
                (true, 0) => Say::Held,
                (false, 1) if page == 3 => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    assert_eq!(
        (run.reads, run.writes),
        (vec![4, 4, 4, 3, 1], vec![4, 1, 2, 1])
    );
    assert_eq!(run.ahead, [4, 4, 3, 1]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize, FENCE_WAIT_US as usize]);
    assert_eq!(
        run.elapsed_us,
        9 * WIDE_CALL_US + FENCE_PACE_US + FENCE_WAIT_US
    );
    assert_eq!(commits(&store, 4), [2; 4]);
}

/// What a history's start offered and gained, as plain values.
struct History {
    run: Run,
    /// The pages of each write call, in the order the calls went out, the calls the store throttled among them.
    offered: Vec<Vec<u16>>,
    /// Each page of a write call that the rule left to the table, with the double's clock as that call began. The
    /// rule's other answers are not recorded here, a page that another writer takes first and a throttled write
    /// that commits among them, though their writes reach the table too.
    tabled: Vec<(u16, u64)>,
    /// The commits of each page: one from its making, and one more for each write the table took.
    committed: Vec<usize>,
}

/// A start over empty pages stored in `formats`, at a double of sixteen pages a call that answers by `rule` and,
/// where `single` is set, throttles every write call of more than one page. The history records every write call
/// ahead of the store's answer. The start is the generation's second, so a page that the first start's fence
/// wrote reads a session below its own.
fn history(formats: &[u16], single: bool, rule: impl Fn(&Asked) -> Vec<Say> + 'static) -> History {
    history_at(formats, single, WIDE_CALL_US, rule)
}

/// [`history`] at a double whose every call takes `call_us`.
fn history_at(
    formats: &[u16],
    single: bool,
    call_us: u64,
    rule: impl Fn(&Asked) -> Vec<Say> + 'static,
) -> History {
    let store = blank_in(formats);
    let pages = formats.len() as u16;
    let offered = Rc::new(RefCell::new(Vec::new()));
    let tabled = Rc::new(RefCell::new(Vec::new()));
    let (calls, table) = (offered.clone(), tabled.clone());
    let watched = move |asked: Asked| {
        let said = rule(&asked);
        if asked.write {
            calls.borrow_mut().push(asked.pages.to_vec());
        }
        if asked.write && !(single && asked.pages.len() > 1) {
            let passed = asked.pages.iter().zip(&said);
            let passed = passed.filter(|(_, say)| **say == Say::Table);
            table
                .borrow_mut()
                .extend(passed.map(|(&page, _)| (page, asked.now)));
        }
        said
    };
    let wide = Wide {
        single,
        call_us,
        ..Wide::ruled(&store, watched)
    };
    let run = started_over(wide, &record_of(pages), 1);
    History {
        run,
        offered: offered.take(),
        tabled: tabled.take(),
        committed: commits(&store, pages),
    }
}

/// The rule of a store that takes every read, and throttles each write of page `p` that begins before
/// `until_us[p]` on the double's clock.
fn throttled_until(until_us: &'static [u64]) -> impl Fn(&Asked) -> Vec<Say> {
    move |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match asked.write {
                true if asked.now < until_us[usize::from(page)] => Say::Held,
                _ => Say::Table,
            })
            .collect()
    }
}

/// `turns` write calls of one page each, which offer `pages` in turn from the first.
fn in_turn(pages: &[u16], turns: usize) -> Vec<Vec<u16>> {
    (0..turns)
        .map(|turn| vec![pages[turn % pages.len()]])
        .collect()
}

/// A narrowed pass that gained nothing leaves the next pass to the page it left out. The shard holds two format-2
/// pages, and the store throttles the write of page 0 for 35 s and that of page 1 for 15 s. The first pass carries
/// both pages and both writes are throttled, so each pass behind it carries one page, page 0 and page 1 in turn,
/// and takes 21 ms: two store calls and the wait. Page 1's write begins 10 ms into every second pass from the third
/// on, at 10 ms + 21 ms · n for even n, and the first of those at or behind 15 s is n = 714, at 15.004 s. That write
/// commits, the next pass follows at once, at 15.014 s, and every pass from there carries page 0, whose write
/// begins at 15.024 s + 21 ms · j: the first at or behind 35 s is j = 952, at 35.016 s. The start ends fenced with
/// that call, at 35.026 s, 20.012 s behind the end of the call that fenced page 1, in 1,668 passes: the first, 714
/// that offer the two pages in turn, and 953 that offer page 0. A loop whose narrowed pass carries the lowest
/// unfenced pages offers page 0 alone in every pass behind the first, and ends unresolved at page 0 once 30 s have
/// passed with no page gained.
#[test]
fn a_narrowed_pass_that_gained_nothing_leaves_the_next_pass_to_the_page_it_left_out() {
    let history = history(&[2, 2], false, throttled_until(&[35_000_000, 15_000_000]));
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 2)));
    let offered = [vec![vec![0, 1]], in_turn(&[0, 1], 714), in_turn(&[0], 953)].concat();
    assert_eq!(history.offered, offered);
    assert_eq!(history.tabled, [(1, 15_004_000), (0, 35_016_000)]);
    assert_eq!(run.elapsed_us, 35_026_000);
    let calls = [vec![2], vec![1; 1_667]].concat();
    assert_eq!((&run.reads, &run.writes), (&calls, &calls));
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 1_666]);
    assert_eq!(history.committed, [2; 2]);
}

/// The same history under the whole read: over two empty format-1 pages, and over a shard whose page 0 alone
/// stands in format 1. Each pass reads every unfenced page, both of them until page 1 is fenced (PLACEMENT), and
/// behind the first pass, whose two writes are throttled, it writes one of the pages it read: page 0 and page 1 in
/// turn, so the two writes commit at the instants of the format-2 case, behind 715 passes that read two pages and
/// 953 that read one. A loop whose narrowed pass writes the first format-1 page it read offers page 0 alone and ends
/// unresolved at page 0 at its span, over either shard; one that takes its turn among the format-1 pages alone
/// does so over the shard of both formats, where page 0 is the one such page.
#[test]
fn a_narrowed_pass_under_the_whole_read_that_gained_nothing_writes_the_page_it_left_out_next() {
    for formats in [[1, 1], [1, 2]] {
        let history = history(&formats, false, throttled_until(&[35_000_000, 15_000_000]));
        let run = &history.run;
        assert_eq!(run.held(), Ok(all_fenced(run.session, 2)), "{formats:?}");
        let offered = [vec![vec![0, 1]], in_turn(&[0, 1], 714), in_turn(&[0], 953)].concat();
        assert_eq!(history.offered, offered, "{formats:?}");
        assert_eq!(
            history.tabled,
            [(1, 15_004_000), (0, 35_016_000)],
            "{formats:?}"
        );
        assert_eq!(run.elapsed_us, 35_026_000, "{formats:?}");
        let reads = [vec![2; 715], vec![1; 953]].concat();
        assert_eq!(run.reads, reads, "{formats:?}");
        // Each write call stands behind a read of every page then unfenced.
        assert_eq!(run.ahead, reads, "{formats:?}");
        assert_eq!(
            run.writes,
            [vec![2], vec![1; 1_667]].concat(),
            "{formats:?}"
        );
        assert_eq!(
            run.waits,
            vec![FENCE_PACE_US as usize; 1_666],
            "{formats:?}"
        );
        assert_eq!(history.committed, [2; 2], "{formats:?}");
    }
}

/// A stalled choice goes round the order. Three pages whose
/// writes the store throttles for 35 s, 25 s and 15 s: the first pass offers all three, and each pass behind it one
/// page, pages 0, 1 and 2 in turn, 21 ms a pass. Page 2's write begins at 10 ms + 21 ms · n for n = 3 and every
/// third n behind it, first at or behind 15 s for n = 714, at 15.004 s. The pass behind that gain offers pages 0
/// and 1 together at 15.024 s; both are throttled, and the passes behind it offer page 0 and page 1 in turn, page
/// 1 at 15.045 s + 21 ms · m for odd m, first at or behind 25 s for m = 475, at 25.020 s. Page 0's write then
/// begins at 25.040 s + 21 ms · j, first at or behind 35 s for j = 475, at 35.015 s, and the start ends fenced at
/// 35.025 s in 1,668 passes. Under the whole read, over three pages of format 1 and over a shard whose page 0
/// alone is of that format, the writes are the same and each pass reads every unfenced page. A loop that offers
/// the lowest page in every narrowed pass ends unresolved at page 0 at its span. A choice that left out only the
/// pages of the pass before it would offer pages 0 and 1 in turn and not page 2 while both stay throttled, and a
/// place that moved once and stood would offer page 1 in every pass from the third on until the store took it.
#[test]
fn a_stalled_choice_goes_round_three_pages_and_fences_each_as_the_store_takes_it() {
    for formats in [[2, 2, 2], [1, 1, 1], [1, 2, 2]] {
        let until = throttled_until(&[35_000_000, 25_000_000, 15_000_000]);
        let history = history(&formats, false, until);
        let run = &history.run;
        assert_eq!(run.held(), Ok(all_fenced(run.session, 3)), "{formats:?}");
        let offered = [
            vec![vec![0, 1, 2]],
            in_turn(&[0, 1, 2], 714),
            vec![vec![0, 1]],
            in_turn(&[0, 1], 476),
            in_turn(&[0], 476),
        ]
        .concat();
        assert_eq!(history.offered, offered, "{formats:?}");
        assert_eq!(
            history.tabled,
            [(2, 15_004_000), (1, 25_020_000), (0, 35_015_000)],
            "{formats:?}"
        );
        assert_eq!(run.elapsed_us, 35_025_000, "{formats:?}");
        let whole = formats[0] == 1;
        let reads = match whole {
            true => [vec![3; 715], vec![2; 477], vec![1; 476]].concat(),
            false => [vec![3], vec![1; 714], vec![2], vec![1; 952]].concat(),
        };
        assert_eq!(run.reads, reads, "{formats:?}");
        assert_eq!(
            run.writes,
            [vec![3], vec![1; 714], vec![2], vec![1; 952]].concat(),
            "{formats:?}"
        );
        assert_eq!(
            run.waits,
            vec![FENCE_PACE_US as usize; 1_665],
            "{formats:?}"
        );
        assert_eq!(history.committed, [2; 3], "{formats:?}");
    }
}

/// The choice moves behind a pass whose page read no value as it does behind a throttled write. Two format-2
/// pages; page 0 reads no value for 35 s and page 1 for 15 s, and every write is taken. A pass with no value read
/// sends no write: it takes a read call of 10 ms and the wait of 100 ms. The first pass asks both pages, and each
/// pass behind it one, page 0 and page 1 in turn; pass k begins at 110 ms · (k - 1), and page 1 is asked in the
/// odd passes. The first of those at or behind 15 s is pass 139, at 15.180 s: the read returns, the write begins
/// at 15.190 s and commits. Every pass from 15.200 s on asks page 0, each 110 ms, and the read at 35.000 s
/// returns: the write begins at 35.010 s and the start ends fenced at 35.020 s. A loop that moved its choice only
/// behind a throttled write would ask page 0 alone and end unresolved at page 0 at its span.
#[test]
fn a_narrowed_pass_whose_page_read_no_value_leaves_the_next_pass_to_the_other_page() {
    let history = history(&[2, 2], false, |asked| {
        const UNREAD_US: [u64; 2] = [35_000_000, 15_000_000];
        let pages = asked.pages.iter();
        pages
            .map(|&page| match asked.write {
                false if asked.now < UNREAD_US[usize::from(page)] => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 2)));
    assert_eq!(history.offered, [[1], [0]]);
    assert_eq!(history.tabled, [(1, 15_190_000), (0, 35_010_000)]);
    assert_eq!(run.elapsed_us, 35_020_000);
    // 139 passes to page 1's fence and 181 behind it, each a read call; all but the first ask one page.
    assert_eq!(run.reads, [vec![2], vec![1; 319]].concat());
    assert_eq!(run.waits, vec![FENCE_WAIT_US as usize; 318]);
    assert_eq!(history.committed, [2; 2]);
}

/// A page read in every pass gets its turn whichever other pages a pass reads. Four empty pages, page 0 alone in
/// format 1. The first pass reads all four and its writes are throttled, so the whole read stands. From then to
/// 31 s, and in the second row to 35 s, page 0 reads no value, and the reads answer pages 1 and 2 in the odd
/// passes behind the first and pages 2 and 3 in the even ones; a pass that read no format-1 page is not held, and
/// writes one of the pages it read. Page 2 is written from 15 s on and the others from the same 31 s or 35 s on.
/// Each such pass takes 120 ms, two calls and the wait behind an unread page, so pass e behind the first begins
/// at 21 ms + 120 ms · (e - 1) and writes 10 ms later. The choice begins behind the last page a stalled pass
/// chose: page 1, then page 2, the page behind it among the pages the next pass read, then round to page 1. So
/// page 2 is offered in every even one of those passes and commits in the 126th, at 15.031 s. Behind it the
/// passes offer the one page they read, page 1 or page 3, until every read returns: in the 260th, begun at
/// 31.101 s, and in the second row in the 293rd, begun at 35.061 s. That pass writes page 0, the page of format
/// 1, 10 ms behind its begin, which ends the whole read, and the next writes pages 1 and 3 20 ms later. A choice
/// by a page's rank among the pages a pass read takes the first of pages 1 and 2 and the second of pages 2 and
/// 3, so it offers pages 1 and 3 and never page 2, and ends unresolved at page 0 at its span.
#[test]
fn a_page_read_in_every_pass_gets_its_turn_whichever_other_pages_a_pass_reads() {
    // The instant the other faults clear, the pass behind the first in which every read returns, and its begin.
    let rows: [(u64, usize, u64); 2] =
        [(31_000_000, 260, 31_101_000), (35_000_000, 293, 35_061_000)];
    for (clear_us, cleared, begun_us) in rows {
        let history = history(&[1, 2, 2, 2], false, move |asked| {
            let pages = asked.pages.iter();
            let first = asked.earlier == 0 || asked.now >= clear_us;
            let odd = asked.earlier % 2 == 1;
            pages
                .map(|&page| match (asked.write, page) {
                    (true, 2) if asked.now >= 15_000_000 => Say::Table,
                    (true, _) if asked.now >= clear_us => Say::Table,
                    (true, _) => Say::Held,
                    (false, _) if first => Say::Table,
                    (false, 2) => Say::Table,
                    (false, 1) if odd => Say::Table,
                    (false, 3) if !odd => Say::Table,
                    (false, _) => Say::Held,
                })
                .collect()
        });
        let run = &history.run;
        assert_eq!(run.held(), Ok(all_fenced(run.session, 4)), "{clear_us}");
        let offered = [
            vec![vec![0, 1, 2, 3]],
            in_turn(&[1, 2], 126),
            in_turn(&[1, 3], cleared - 127),
            vec![vec![0], vec![1, 3]],
        ]
        .concat();
        assert_eq!(history.offered, offered, "{clear_us}");
        let taken = [
            (2, 15_031_000),
            (0, begun_us + 10_000),
            (1, begun_us + 30_000),
            (3, begun_us + 30_000),
        ];
        assert_eq!(history.tabled, taken, "{clear_us}");
        assert_eq!(run.elapsed_us, begun_us + 40_000, "{clear_us}");
        let reads = [vec![4; 127], vec![3; cleared - 126], vec![2]].concat();
        assert_eq!(run.reads, reads, "{clear_us}");
        let (pace, wait) = (FENCE_PACE_US as usize, FENCE_WAIT_US as usize);
        let waits = [vec![pace], vec![wait; cleared - 1]].concat();
        assert_eq!(run.waits, waits, "{clear_us}");
        assert_eq!(history.committed, [2; 4], "{clear_us}");
    }
}

/// The first writing pass of a whole read offers the format-1 page, behind a pass that the hold kept from writing
/// and whatever place the passes ahead of the whole read had reached. Five empty pages, page 0 alone in format 1,
/// at a store that throttles every write call of more than one page.
///
/// First row: page 0 reads no value in the first pass. That pass writes the four pages it read, and the call is
/// throttled, so the limit goes to one. The second pass carries page 0 alone and reads it: a format-1 page beside
/// four pages it did not read, so it is held and writes nothing, and the whole read begins. The third pass reads
/// all five and writes page 0, which ends the whole read; the passes behind it carry two pages and one in turn.
/// A loop that moved its choice behind the held pass would write page 1 in the third pass and read every unfenced
/// page until page 0's turn came round.
///
/// Second row: page 0 reads no value in the first three passes, and the first write of page 1 alone is throttled.
/// The second pass carries page 0 and reads nothing, the third carries page 1 and stalls, so the choice stands
/// behind page 1 in page order; the passes behind it fence pages 2 and 3, and the seventh carries pages 4 and 0,
/// reads page 0 beside page 1, which it did not read, and is held. The whole read begins there, and its first
/// pass that writes offers pages 0 and 1, the first two of its order. A loop that kept the place of the page
/// order would offer pages 1 and 4 there, and the format-1 page only behind them.
#[test]
fn the_first_writing_pass_of_a_whole_read_offers_the_format_1_page_behind_a_held_pass() {
    let (pace, wait) = (FENCE_PACE_US as usize, FENCE_WAIT_US as usize);
    let first = history(&[1, 2, 2, 2, 2], true, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (false, 0, 0) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &first.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    assert_eq!(run.reads, [5, 1, 5, 2, 1, 2, 1, 2, 1, 1]);
    let offered: [&[u16]; 9] = [
        &[1, 2, 3, 4],
        &[0],
        &[1, 2],
        &[1],
        &[2, 3],
        &[2],
        &[3, 4],
        &[3],
        &[4],
    ];
    assert_eq!(first.offered, offered);
    assert_eq!(run.waits, [wait, pace, pace, pace, pace]);
    assert_eq!(first.committed, [2; 5]);

    let second = history(&[1, 2, 2, 2, 2], true, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (false, 0..3, 0) => Say::Held,
                (true, 1, _) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &second.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    assert_eq!(run.reads, [5, 1, 1, 1, 2, 1, 2, 3, 3, 2, 1, 1]);
    let offered: [&[u16]; 10] = [
        &[1, 2, 3, 4],
        &[1],
        &[2],
        &[3, 4],
        &[3],
        &[0, 1],
        &[0],
        &[1, 4],
        &[1],
        &[4],
    ];
    assert_eq!(second.offered, offered);
    assert_eq!(run.waits, [wait, wait, pace, pace, pace, pace, pace]);
    assert_eq!(second.committed, [2; 5]);
}

/// A whole read that ends with no page fenced leaves the next choice to the lowest page. Four empty pages, page 0
/// alone in format 1. The first pass's four writes are throttled, so the whole read begins and the limit is one.
/// The second pass writes page 0 and the third page 1, both throttled, and the choice stands behind page 1. Another
/// writer rewrites page 2 ahead of the fourth pass's write, which fails its condition: a write answered, so the
/// limit is every page. The fifth pass writes all four; the fence of an earlier start takes page 0 ahead of it
/// and stores that page in format 2, and the other three writes are throttled. The sixth pass reads four pages of
/// format 2: it ends the whole read, and its four writes are throttled, so it fences nothing and the limit is
/// one. The order is the page order again, and the seventh pass offers page 0, then the store takes every write.
/// A loop that kept its place across the end of the whole read would begin behind page 1 and offer page 2 in the
/// seventh pass, then pages 0 and 3, and page 1 last.
#[test]
fn a_whole_read_that_ends_with_no_page_fenced_leaves_the_next_choice_to_the_lowest_page() {
    let history = history(&[1, 2, 2, 2], false, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (true, 0..3 | 5, _) => Say::Held,
                (true, 3, _) | (true, 4, 0) => Say::Taken,
                (true, 4, _) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    assert_eq!(run.reads, [4, 4, 4, 4, 4, 4, 1, 2, 1]);
    let offered: [&[u16]; 9] = [
        &[0, 1, 2, 3],
        &[0],
        &[1],
        &[2],
        &[0, 1, 2, 3],
        &[0, 1, 2, 3],
        &[0],
        &[1, 2],
        &[3],
    ];
    assert_eq!(history.offered, offered);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 6]);
    // One commit from each page's making, one where another writer took the page, and one from its fence.
    assert_eq!(history.committed, [3, 2, 3, 2]);
}

/// A gain under the whole read offers a stalled format-1 page again first. Five empty pages, page 0 alone in
/// format 1, at a store that throttles every write call of more than one page and the first write of page 0 alone.
/// The first pass's call of five is throttled; the second writes page 0 alone and is throttled, so the choice moves
/// behind it and the third writes page 1, which commits. Behind that gain the choice begins at the first page
/// again: the fourth pass offers pages 0 and 2, a call of two that is throttled, and the fifth page 0 alone,
/// which commits and ends the whole read. The passes read 5, 5, 5, 4 and 4 pages and then carry by the page
/// limit. A loop whose place stood behind the gain would offer the format-2 pages to the last and read every
/// unfenced page in each pass until page 0's turn came round: 5, 5, 5, 4, 4, 3, 3, 2, 2 and 1 pages.
///
/// The second row holds the same store over 2,400 pages at 10 ms a call. Three passes read 2,400 pages and two
/// 2,399, 750 read calls; behind them 2,398 pages are left, fenced by a throttled call of two and a call of one
/// for each page but the last, 4,795 passes of one read call and one write call. That is 10,494 store calls and
/// 2,400 waits, 107.34 s, and 19,190 page reads. With a place that stood behind the gain every pass would read
/// every unfenced page, and the start would end unresolved at its limit of 600 s.
#[test]
fn a_gain_under_the_whole_read_offers_a_stalled_format_1_page_again_first() {
    let once = |asked: &Asked| {
        vec![
            if asked.write && asked.earlier == 1 {
                Say::Held
            } else {
                Say::Table
            };
            asked.pages.len()
        ]
    };
    let small = history(&[1, 2, 2, 2, 2], true, once);
    let run = &small.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    assert_eq!(run.reads, [5, 5, 5, 4, 4, 2, 1, 2, 1, 1]);
    let offered: [&[u16]; 10] = [
        &[0, 1, 2, 3, 4],
        &[0],
        &[1],
        &[0, 2],
        &[0],
        &[2, 3],
        &[2],
        &[3, 4],
        &[3],
        &[4],
    ];
    assert_eq!(small.offered, offered);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 5]);
    assert_eq!(small.committed, [2; 5]);

    const PAGES: usize = 2_400;
    let mut formats = vec![2; PAGES];
    formats[0] = 1;
    let behind_150 = |asked: &Asked| {
        vec![
            if asked.write && asked.earlier == 150 {
                Say::Held
            } else {
                Say::Table
            };
            asked.pages.len()
        ]
    };
    let large = history(&formats, true, behind_150);
    let run = &large.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, PAGES)));
    assert_eq!(run.reads.iter().sum::<usize>(), 19_190);
    assert_eq!(run.reads.len() + run.writes.len(), 10_494);
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 2_400]);
    assert_eq!(run.elapsed_us, 107_340_000);
    assert!(run.elapsed_us < FENCE_LIMIT_US);
    assert_eq!(large.committed, vec![2; PAGES]);
}

/// A gain and a narrowed limit leave the choice where it began. Five format-2 pages at a store that takes single
/// writes alone: the call of five is throttled, page 0 commits alone, the call of pages 1 and 2 is throttled for
/// its size and narrows the limit, and page 1 commits alone, and so on to page 4. No pass stalls at a limit that
/// stands, so every choice begins at the lowest unfenced page. A place that moved behind the pass that narrowed
/// the limit would offer page 3 in the fourth call, behind the pages 1 and 2 of the throttled call.
#[test]
fn a_gain_and_a_narrowed_limit_leave_the_choice_where_it_began() {
    let history = history(&[2; 5], true, |asked| vec![Say::Table; asked.pages.len()]);
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    let offered: [&[u16]; 9] = [
        &[0, 1, 2, 3, 4],
        &[0],
        &[1, 2],
        &[1],
        &[2, 3],
        &[2],
        &[3, 4],
        &[3],
        &[4],
    ];
    assert_eq!(history.offered, offered);
    assert_eq!(history.committed, [2; 5]);
}

/// A gain behind a full round leaves the choice behind the last stalled page. Four pages whose first five write
/// calls the store throttles: the call of four, then pages 0, 1, 2 and 3 alone, one round. The sixth call offers
/// page 0 again and commits, and the limit doubles. The choice begins behind page 3, the last stalled page, so
/// the seventh call offers pages 1 and 2, the first two pages still unfenced, and the eighth page 3. Under the
/// whole read, over four format-1 pages, the gain returns the choice to the first page, and the calls are the
/// same. A place kept as the count of pages passed over is 4 behind the round and names the second of the three
/// pages left: such a loop offers pages 2 and 3 in the seventh call.
#[test]
fn a_gain_behind_a_full_round_leaves_the_choice_behind_the_last_stalled_page() {
    for formats in [[2; 4], [1; 4]] {
        let history = history(&formats, false, |asked| {
            let held = asked.write && asked.earlier < 5;
            let say = match held {
                true => Say::Held,
                false => Say::Table,
            };
            vec![say; asked.pages.len()]
        });
        let run = &history.run;
        assert_eq!(run.held(), Ok(all_fenced(run.session, 4)), "{formats:?}");
        let offered: [&[u16]; 8] = [&[0, 1, 2, 3], &[0], &[1], &[2], &[3], &[0], &[1, 2], &[3]];
        assert_eq!(history.offered, offered, "{formats:?}");
        assert_eq!(history.committed, [2; 4], "{formats:?}");
    }
}

/// A stalled pass of two pages moves the choice behind both, and a pass that fenced one page leaves the choice
/// there, whether it left the limit as it was or narrowed it. Four format-2 pages; another writer rewrites a page
/// ahead of some of the fence's writes, which then fail their condition. In the first call pages 0 and 1 fail it
/// and pages 2 and 3 are throttled, so the limit is two, the writes that answered. The second call offers pages 0
/// and 1 and the third pages 2 and 3; every write fails its condition, the limit stands at two, and each pass
/// moves the choice behind its two pages. The fourth call goes round to pages 0 and 1, and page 1 commits.
///
/// First row: page 0 fails its condition again, which leaves the limit at two and the choice behind page 3. So
/// the fifth call offers pages 0 and 2, the first two unfenced pages, and the sixth page 3. A place that moved by
/// one page behind a stalled pass would offer pages 1 and 2 in the third call, and a place kept as a count, 4
/// behind two passes, would offer pages 2 and 3 in the fifth.
///
/// Second row: page 0 is throttled in the fourth call, so one write of two answered and the limit narrows to one.
/// The choice still stands behind page 3, the last of the order: the fifth call offers page 0, and the sixth
/// pages 2 and 3. The count of 4 would name the second of the three pages left and offer page 2 in the fifth.
#[test]
fn a_stalled_pass_of_two_pages_moves_the_choice_behind_both_and_a_partial_gain_leaves_it_there() {
    // What the store says of page 0 in the fourth call, the calls offered, and each page's commits: one from its
    // making, one from each rewrite by the other writer, and one from its fence.
    type Row = (Say, [&'static [u16]; 6], [usize; 4]);
    let rows: [Row; 2] = [
        (
            Say::Taken,
            [&[0, 1, 2, 3], &[0, 1], &[2, 3], &[0, 1], &[0, 2], &[3]],
            [5, 4, 3, 3],
        ),
        (
            Say::Held,
            [&[0, 1, 2, 3], &[0, 1], &[2, 3], &[0, 1], &[0], &[2, 3]],
            [4, 4, 3, 3],
        ),
    ];
    for (fourth, offered, committed) in rows {
        let history = history(&[2; 4], false, move |asked| {
            let pages = asked.pages.iter();
            pages
                .map(|&page| match (asked.write, asked.earlier, page) {
                    (true, 0, 0 | 1) => Say::Taken,
                    (true, 0, _) => Say::Held,
                    (true, 1 | 2, _) => Say::Taken,
                    (true, 3, 0) => fourth,
                    _ => Say::Table,
                })
                .collect()
        });
        let run = &history.run;
        assert_eq!(run.held(), Ok(all_fenced(run.session, 4)), "{offered:?}");
        assert_eq!(history.offered, offered);
        assert_eq!(run.waits, [FENCE_PACE_US as usize; 4], "{offered:?}");
        assert_eq!(history.committed, committed, "{offered:?}");
    }
}

/// A page whose throttled write committed takes a second turn inside a round. Three empty pages, pages 0 and 1 in
/// format 1. The first pass's three writes are throttled and none commits, so the whole read begins and the limit
/// is one. The second pass writes page 0: the store throttles the write and commits it, so the page stands in
/// format 2 under the tenure's fence and is not fenced, since no write of it was acknowledged. The third pass
/// writes page 1, throttled with no commit, and the place is page 1 of format 1. The fourth pass reads page 0 as
/// a page of another format than format 1: it stands behind the place, ahead of page 2, and the pass offers it
/// again, though page 2, read in every pass, has had no turn. That write is acknowledged, and the fifth pass
/// writes pages 1 and 2. A choice that left out the pages already offered in the round would offer page 2 in the
/// fourth pass; the loop keeps no such list, and a page whose write has committed is the one that comes again.
#[test]
fn a_page_whose_throttled_write_committed_takes_a_second_turn_inside_a_round() {
    let history = history(&[1, 1, 2], false, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (true, 0, _) | (true, 2, _) => Say::Held,
                (true, 1, _) => Say::Kept,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 3)));
    let offered: [&[u16]; 5] = [&[0, 1, 2], &[0], &[1], &[0], &[1, 2]];
    assert_eq!(history.offered, offered);
    assert_eq!(run.reads, [3, 3, 3, 3, 2]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 3]);
    // Page 0: its making, the throttled write that committed, and the write that fenced it.
    assert_eq!(history.committed, [3, 2, 2]);
}

/// A stalled choice that goes round the end of the page order ends at its last page in the round, which is not
/// the highest page it carried. Five format-2 pages; another writer rewrites a page ahead of some of the fence's
/// writes, which then fail their condition. In the first call pages 0 and 1 fail it and the other three are
/// throttled, so the limit is two. The second call offers pages 0 and 1, the third pages 2 and 3 and the fourth
/// page 4 and, round the end of the order, page 0, sent as pages 0 and 4; every write fails its condition, so
/// each pass stalls. The round of the fourth ended at page 0, so the fifth call offers pages 1 and 2. A place
/// taken from the highest page a pass carried would stand behind page 4 and offer pages 0 and 1 again. The store
/// takes the fifth call, and the sixth carries page 0 behind pages 3 and 4, all sent in page order.
#[test]
fn a_stalled_choice_round_the_end_of_the_page_order_ends_at_its_last_page_in_the_round() {
    let history = history(&[2; 5], false, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (true, 0, 0 | 1) => Say::Taken,
                (true, 0, _) => Say::Held,
                (true, 1..4, _) => Say::Taken,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    let offered: [&[u16]; 6] = [
        &[0, 1, 2, 3, 4],
        &[0, 1],
        &[2, 3],
        &[0, 4],
        &[1, 2],
        &[0, 3, 4],
    ];
    assert_eq!(history.offered, offered);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 4]);
    // One commit from each page's making, one from each rewrite by the other writer, and one from its fence.
    assert_eq!(history.committed, [5, 4, 3, 3, 3]);
}

/// Behind each gain under the whole read the format-1 pages a pass read come first again, a pass for the call of
/// two and one for each of them. Five empty pages, pages 0 and 1 in format 1, at a store that throttles every
/// write call of more than one page and the writes of pages 0 and 1 in its first twelve write calls. Behind the
/// throttled call of five the passes write page 0, page 1 and page 2, which commits. The choice begins at the
/// first page again: pages 0 and 1 together, throttled, then page 0, page 1 and page 3, which commits; and the
/// same four calls once more to page 4. Each gain of a format-2 page is so followed by three passes that offer
/// the two format-1 pages, each a read of every unfenced page. The thirteenth call, pages 0 and 1, is throttled
/// for its size, and the store takes page 0 and then page 1 alone. A place that stood behind a gain would offer
/// pages 3 and 4 behind page 2's gain, and page 3 next.
#[test]
fn behind_each_gain_under_the_whole_read_the_format_1_pages_a_pass_read_come_first_again() {
    let history = history(&[1, 1, 2, 2, 2], true, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (true, 0..12, 0 | 1) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &history.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    let offered: [&[u16]; 15] = [
        &[0, 1, 2, 3, 4],
        &[0],
        &[1],
        &[2],
        &[0, 1],
        &[0],
        &[1],
        &[3],
        &[0, 1],
        &[0],
        &[1],
        &[4],
        &[0, 1],
        &[0],
        &[1],
    ];
    assert_eq!(history.offered, offered);
    assert_eq!(run.reads, [5, 5, 5, 5, 4, 4, 4, 4, 3, 3, 3, 3, 2, 2, 1]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 10]);
    assert_eq!(history.committed, [2; 5]);
}

/// A pass that fenced a page and narrowed the limit leaves the choice behind the last stalled page. Another
/// writer rewrites a page ahead of some of the fence's writes, which then fail their condition; every page is of
/// format 2, so a pass reads the pages it carries.
///
/// First row, four pages. In the first call pages 0 and 1 fail their condition and pages 2 and 3 are throttled,
/// so the limit is two. The second call offers pages 0 and 1, both fail their condition, and the choice stands
/// behind page 1. The third offers pages 2 and 3: page 2 commits and page 3 is throttled, so one write of two
/// answered and the limit narrows to one. The place still stands behind page 1, so the fourth call offers page 3,
/// the next unfenced page behind it, and the fifth pages 0 and 1. A loop that gave up its place behind a pass
/// that fenced a page and narrowed the limit would offer page 0 in the fourth call.
///
/// Second row, five pages. In the first call pages 0, 1 and 2 fail their condition and pages 3 and 4 are
/// throttled, so the limit is three. The second call offers pages 0, 1 and 2, all fail their condition, and the
/// choice stands behind page 2. The third goes round the end of the order: pages 3, 4 and 0, sent as 0, 3 and 4.
/// Page 4 commits and pages 0 and 3 are throttled, so the limit narrows to one. The place still stands behind
/// page 2, so the fourth call offers page 3. A loop that began again at the lowest page whose write the third
/// call left unfenced would offer page 0 there; in the first row that page is page 3, which the place gives too.
#[test]
fn a_gain_that_narrows_the_limit_leaves_the_choice_behind_the_last_stalled_page() {
    let four = history(&[2; 4], false, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (true, 0, 0 | 1) | (true, 1, _) => Say::Taken,
                (true, 0, _) | (true, 2, 3) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &four.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 4)));
    let offered: [&[u16]; 5] = [&[0, 1, 2, 3], &[0, 1], &[2, 3], &[3], &[0, 1]];
    assert_eq!(four.offered, offered);
    assert_eq!(run.reads, [4, 2, 2, 1, 2]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 3]);
    // Pages 0 and 1: their making, two rewrites by the other writer and their fence.
    assert_eq!(four.committed, [4, 4, 2, 2]);

    let five = history(&[2; 5], false, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, asked.earlier, page) {
                (true, 0, 0..3) | (true, 1, _) => Say::Taken,
                (true, 0, _) | (true, 2, 0 | 3) => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &five.run;
    assert_eq!(run.held(), Ok(all_fenced(run.session, 5)));
    let offered: [&[u16]; 6] = [
        &[0, 1, 2, 3, 4],
        &[0, 1, 2],
        &[0, 3, 4],
        &[3],
        &[0, 1],
        &[2],
    ];
    assert_eq!(five.offered, offered);
    assert_eq!(run.reads, [5, 3, 3, 1, 2, 1]);
    assert_eq!(run.waits, [FENCE_PACE_US as usize; 3]);
    // Pages 0, 1 and 2: their making, two rewrites by the other writer and their fence.
    assert_eq!(five.committed, [4, 4, 4, 2, 2]);
}

/// A throttle that lifts for every page together can still end the start unresolved, at one call time for every
/// call. Seventeen empty pages, page 0 alone in format 1, sixteen a call and 65 ms a call; every read returns.
/// The store throttles every write that begins before 29.990 s and takes every write from then on, and of the
/// throttled writes it commits one, the write of one page that begins at 587 ms, whichever page that is. The
/// first pass takes four calls and the wait of 1 ms, 261 ms, and the whole read begins. Each pass behind it
/// reads seventeen pages in two calls and writes one page, 196 ms with its wait, so its write begins at
/// 391 ms + 196 ms · k. The first offers page 0, which stalls, so the second offers page 1 at 587 ms: that write
/// commits and is throttled, page 1 stands unfenced in format 2 under the tenure's fence, and page 0 stays in
/// format 1. The passes go on round the seventeen pages, each a read of all of them. The last write before the
/// lift begins at 29.987 s (k = 151), and the wait behind it ends at 30.053 s, past the span with no page
/// fenced: the start ends unresolved at page 0.
///
/// A loop that offered the lowest page in every pass offers page 0 at 587 ms. That page then stands in format 2,
/// the pass behind it ends the whole read with its write throttled at 783 ms, and the passes behind that read
/// one page in one call, 131 ms a pass, their writes of page 0 beginning at 914 ms + 131 ms · j. The write of
/// j = 222 begins at 29.996 s, behind the lift, and is taken. The case runs the loop it has, so it holds that
/// contrast by asking the fixture's rule itself at both instants: a write that begins at 29.987 s is throttled,
/// and a write of page 0 that begins at 29.996 s is taken. A lift moved behind 29.996 s would throttle both
/// orders' last writes and end both starts unresolved.
#[test]
fn a_throttle_that_lifts_for_every_page_together_can_still_end_the_start_unresolved() {
    const CALL_US: u64 = 65_000;
    fn lifting(asked: &Asked) -> Vec<Say> {
        let lifted = asked.now >= 29_990_000;
        let kept = asked.pages.len() == 1 && asked.now == 587_000;
        let say = match (asked.write, lifted, kept) {
            (true, false, true) => Say::Kept,
            (true, false, false) => Say::Held,
            _ => Say::Table,
        };
        vec![say; asked.pages.len()]
    }
    let mut formats = [2; 17];
    formats[0] = 1;
    let history = history_at(&formats, false, CALL_US, lifting);
    let run = &history.run;
    assert_eq!(run.held(), Err(FenceRefused::Unresolved { page: 0 }));
    let every: Vec<u16> = (0..17).collect();
    let offered = [vec![every[..16].to_vec(), vec![16]], in_turn(&every, 152)].concat();
    assert_eq!(history.offered, offered);
    assert_eq!(run.reads, [16, 1].repeat(153));
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 153]);
    assert_eq!(run.elapsed_us, 30_053_000);
    assert!(history.tabled.is_empty(), "{:?}", history.tabled);
    // Page 1: its making and the throttled write that committed, which stored the tenure's fence on it.
    let mut committed = vec![1; 17];
    committed[1] = 2;
    assert_eq!(history.committed, committed);
    assert_eq!(run.under(run.session), [1]);
    let write = |now: u64, page: u16| {
        let asked = Asked {
            write: true,
            now,
            earlier: 0,
            pages: &[page],
        };
        lifting(&asked)
    };
    assert!(write(29_987_000, 15) == [Say::Held]);
    assert!(write(29_996_000, 0) == [Say::Table]);
}

/// A round longer than the span ends the start before a page's second turn. 2,400 format-2 pages at 10 ms a call;
/// the store throttles the write of page 0 for 20 s and every other write for 35 s. The first pass takes 300
/// store calls, 3 s, and every write is throttled. Each pass behind it offers one page, 21 ms a pass, and moves
/// the choice on: pages 0 to 1,285, each once. No page is gained, so behind pass 1,287, at 30.007 s, the span has
/// passed and the start ends unresolved at page 0, though the store would have taken page 0 from 20 s on: its one
/// turn came at 3.011 s, and the round of 2,400 pages is longer than the span. A loop that offered the lowest
/// unfenced page in every pass would have fenced page 0 at 20 s and page 1 at 35 s, inside the span behind that
/// gain. The round gives up that history for the one where the lowest page stays throttled and another is free.
#[test]
fn a_round_longer_than_the_span_ends_the_start_before_a_page_s_second_turn() {
    const PAGES: u16 = 2_400;
    let history = history(&vec![2; PAGES.into()], false, |asked| {
        let pages = asked.pages.iter();
        pages
            .map(|&page| match (asked.write, page) {
                (true, 0) if asked.now < 20_000_000 => Say::Held,
                (true, 1..) if asked.now < 35_000_000 => Say::Held,
                _ => Say::Table,
            })
            .collect()
    });
    let run = &history.run;
    assert_eq!(run.held(), Err(FenceRefused::Unresolved { page: 0 }));
    let every: Vec<u16> = (0..PAGES).collect();
    let first = every.chunks(16).map(<[u16]>::to_vec);
    let offered: Vec<Vec<u16>> = first.chain((0..1_286).map(|page| vec![page])).collect();
    assert_eq!(history.offered, offered);
    assert!(history.tabled.is_empty(), "{:?}", history.tabled);
    assert_eq!(run.elapsed_us, 30_007_000);
    assert_eq!(run.waits, vec![FENCE_PACE_US as usize; 1_287]);
    assert_eq!(history.committed, vec![1; PAGES.into()]);
}

#[test]
fn a_store_class_that_states_one_request_in_flight_gets_calls_of_sixteen() {
    let record = record_of(64);
    let store = seeded_with(record);
    let run = started_wide(&store, &record, 0, (1, 1), false);
    assert_eq!(run.held(), Ok(all_fenced(run.session, 64)));
    assert_eq!((run.reads, run.writes), (vec![16; 4], vec![16; 4]));
}

/// A predecessor's held coverage write of page 40 commits between the successor's reads and its first write call,
/// so the successor's write of page 40 fails its version condition while the other 63 writes of that call commit.
#[test]
fn a_fence_write_refused_in_the_middle_of_a_wide_call_leaves_its_page_to_the_next_pass_which_carries_the_entry_that_refused_it()
 {
    use crate::storage::CacheVersion;
    use crate::storage::page_coverage::{Interval, key_on};
    let record = record_of(128);
    let store = seeded_with(record);
    let mut first_client = client(&store);
    let earlier = session_at(record.generation.get(), 0);
    let mut first = Fencing::fenced(
        &mut first_client,
        &record,
        &earlier,
        INTERVALS,
        FENCE_ROUNDS,
    )
    .unwrap();
    let late = (
        key_on(40, record.pages, 0),
        Interval::new(CacheVersion(5), CacheVersion(9)).unwrap(),
    );
    store.schedule(Arm::Hold);
    let held_back = first.cover_page(&mut first_client, &[late]);
    let run = started_wide(&store, &record, 1, (64, 3), true);
    let carried = run.fenced.as_ref().is_ok_and(|fencing| {
        let coverage = fencing.coverage().expect("a complete fencing");
        (5..=9).all(|version| coverage.covers(&late.0, CacheVersion(version)))
    });
    let mut expected = vec![3; 128];
    expected[40] = 4;
    assert_eq!(held_back, Ok(Progress::Unresolved));
    assert_eq!(run.held(), Ok(all_fenced(run.session, 128)));
    assert_eq!((run.reads, run.writes), (vec![64, 64, 1], vec![64, 64, 1]));
    assert_eq!(commits(&store, 128), expected);
    assert!(carried, "the entry that committed under the fence's read");
}

#[test]
fn a_fence_write_of_a_wide_call_whose_reply_is_lost_is_written_again_by_the_next_pass() {
    for commit in [false, true] {
        let record = record_of(128);
        let store = seeded_with(record);
        let mut arms = vec![Arm::Pass; 128 + 20];
        arms.push(Arm::Timeout { commit });
        schedule(&store, &arms);
        let run = started_wide(&store, &record, 0, (64, 4), false);
        let mut commits = commits(&store, 128);
        commits.sort_unstable();
        let mut expected = vec![2; 128];
        expected[127] += usize::from(commit);
        assert_eq!(
            run.held(),
            Ok(all_fenced(run.session, 128)),
            "commit {commit}"
        );
        assert_eq!(
            (run.reads, run.writes),
            (vec![64, 64, 1], vec![64, 64, 1]),
            "commit {commit}"
        );
        assert_eq!(commits, expected, "commit {commit}");
    }
}

#[test]
fn a_wide_call_the_store_throttles_leaves_the_call_behind_it_going_and_the_next_pass_waits_and_carries_what_the_pass_answered()
 {
    let rows: [(u16, usize, bool, Vec<usize>); 5] = [
        (128, 64, false, vec![64, 64, 64]),
        (128, 64, true, vec![64, 64, 64]),
        (128, 16, false, vec![64, 64, 16]),
        (64, 32, false, vec![64, 32]),
        (64, 48, false, vec![64, 16, 32]),
    ];
    for (pages, throttled, commit, calls) in rows {
        let record = record_of(pages);
        let store = seeded_with(record);
        let mut arms = vec![Arm::Pass; pages.into()];
        arms.extend(vec![Arm::Throttled { commit }; throttled]);
        schedule(&store, &arms);
        let run = started_wide(&store, &record, 0, (64, 5), false);
        let row = format!("{throttled} of {pages} throttled, commit {commit}");
        let mut commits = commits(&store, pages);
        commits.sort_unstable();
        let mut expected = vec![2; usize::from(pages) - throttled];
        expected.extend(vec![2 + usize::from(commit); throttled]);
        assert_eq!(
            run.held(),
            Ok(all_fenced(run.session, pages.into())),
            "{row}"
        );
        assert_eq!((&run.reads, &run.writes), (&calls, &calls), "{row}");
        assert_eq!(run.waits, [FENCE_PACE_US as usize], "{row}");
        assert_eq!(commits, expected, "{row}");
    }
}

#[test]
fn a_start_cut_off_at_any_request_of_a_wide_fence_holds_no_coverage_and_the_next_start_fences_every_page()
 {
    let record = record_of(128);
    let mut apart = 0;
    for taken in (0..=256).step_by(8).chain([129, 191, 193, 255]) {
        let store = seeded_with(record);
        let mut arms = vec![Arm::Pass; taken];
        arms.extend(vec![Arm::Unavailable; 8 * 128]);
        schedule(&store, &arms);
        let cut = started_wide(&store, &record, 0, (64, 6), false);
        store.0.borrow_mut().unschedule();
        let written = taken.saturating_sub(128);
        let under = cut.under(cut.session);
        let next = started_wide(&store, &record, 1, (64, 7), false);
        let expected: Vec<usize> = (0..128)
            .map(|page| 2 + usize::from(under.contains(&page)))
            .collect();
        apart += usize::from(!under.iter().copied().eq(0..written as u16));
        assert_eq!(under.len(), written, "{taken} requests");
        assert_eq!(cut.fenced.is_ok(), taken == 256, "{taken} requests");
        assert_eq!(
            next.held(),
            Ok(all_fenced(next.session, 128)),
            "{taken} requests"
        );
        assert_eq!(commits(&store, 128), expected, "{taken} requests");
    }
    assert!(
        apart >= 16,
        "{apart} cuts left the fenced pages apart from a prefix of the pages"
    );
}

#[test]
fn a_page_under_a_newer_fence_in_the_middle_of_a_wide_call_ends_the_start_with_no_write_and_no_call_behind_it()
 {
    let record = record_of(128);
    let store = seeded_with(record);
    let later = session_at(record.generation.get(), 1);
    let mut holder = Fencing::new(&record, &later, INTERVALS).unwrap();
    let held_page = holder.fence(&mut client(&store), 40);
    let run = started_wide(&store, &record, 0, (64, 8), false);
    let mut expected = vec![1; 128];
    expected[40] = 2;
    assert_eq!(held_page, Ok(Progress::Done));
    assert_eq!(
        run.held(),
        Err(FenceRefused::Fence(Withdraw::NewerFence {
            page: 40,
            fence: later.get()
        }))
    );
    assert_eq!((run.reads, run.writes), (vec![64], vec![]));
    assert_eq!(commits(&store, 128), expected);
}

#[test]
fn a_fence_at_a_table_short_of_read_capacity_waits_behind_its_unread_pages_and_ends_fenced_at_either_width()
 {
    for width in [16, 64] {
        let record = record_of(1_024);
        let store = seeded_with(record);
        let wide = Wide {
            read_rate: 400,
            ..Wide::over(&store, width, 9)
        };
        let run = started_over(wide, &record, 0);
        let asked: usize = run.reads.iter().sum();
        assert_eq!(run.held(), Ok(all_fenced(run.session, 1_024)), "at {width}");
        assert!(
            (2_560_000..3_500_000).contains(&run.elapsed_us),
            "at {width}: {} us",
            run.elapsed_us
        );
        assert!(!run.waits.is_empty(), "at {width}");
        assert!(asked <= 3 * 1_024, "at {width}: {asked} reads");
        assert_eq!(commits(&store, 1_024), vec![2; 1_024], "at {width}");
    }
}

#[test]
fn a_fence_at_a_store_class_with_a_clock_that_answers_no_read_asks_one_page_a_pass_and_ends_at_its_span()
 {
    let record = record_of(128);
    let store = seeded_with(record);
    schedule(&store, &vec![Arm::Unavailable; 128 + 272]);
    let run = started_wide(&store, &record, 0, (64, 10), false);
    let mut reads = vec![64, 64];
    reads.extend(vec![1; 272]);
    assert_eq!(run.held(), Err(FenceRefused::Unresolved { page: 0 }));
    assert_eq!((run.reads, run.writes), (reads, vec![]));
    assert_eq!(run.waits, vec![FENCE_WAIT_US as usize; 273]);
    assert_eq!(run.elapsed_us, FENCE_SPAN_US + 40_000);
    assert_eq!(commits(&store, 128), vec![1; 128]);
}

#[test]
fn a_fence_pass_that_left_fewer_than_half_of_its_pages_unread_keeps_the_next_pass_at_its_size() {
    let record = record_of(256);
    let store = seeded_with(record);
    let mut arms = vec![Arm::Pass; 64];
    arms.extend(vec![Arm::Unavailable; 192]);
    arms.extend(vec![Arm::Pass; 64 + 40]);
    arms.extend(vec![Arm::Unavailable; 24]);
    schedule(&store, &arms);
    let run = started_wide(&store, &record, 0, (64, 11), false);
    assert_eq!(run.held(), Ok(all_fenced(run.session, 256)));
    assert_eq!(run.reads, [64, 64, 64, 64, 64, 64, 64, 24]);
    assert_eq!(run.writes, [64, 40, 64, 64, 24]);
    assert_eq!(run.waits, [FENCE_WAIT_US as usize; 2]);
    assert_eq!(commits(&store, 256), vec![2; 256]);
}

#[test]
fn a_fence_whose_store_answers_no_read_and_then_every_read_doubles_its_passes_from_one_page_and_ends_fenced_past_its_span()
 {
    for (dark, elapsed_us) in [(5, 830_000), (271, FENCE_SPAN_US + 90_000)] {
        let record = record_of(128);
        let store = seeded_with(record);
        schedule(&store, &vec![Arm::Unavailable; 128 + dark]);
        let run = started_wide(&store, &record, 0, (64, 12), false);
        let grown = [1, 2, 4, 8, 16, 32, 64, 1];
        let mut reads = vec![64, 64];
        reads.extend(vec![1; dark]);
        reads.extend(grown);
        assert_eq!(
            run.held(),
            Ok(all_fenced(run.session, 128)),
            "{dark} passes"
        );
        assert_eq!((run.reads, run.writes), (reads, grown.to_vec()));
        assert_eq!(run.waits, vec![FENCE_WAIT_US as usize; 1 + dark]);
        assert_eq!(run.elapsed_us, elapsed_us, "{dark} passes");
        assert_eq!(commits(&store, 128), vec![2; 128], "{dark} passes");
    }
}

#[test]
fn a_fence_reaches_a_store_class_that_states_the_bytes_of_a_call_in_calls_of_the_pages_those_bytes_hold_at_the_shard_s_page_cap()
 {
    let rows: [(u32, usize, Vec<usize>); 5] = [
        (409_554, 6_553_600, vec![16; 4]),
        (409_600, 6_553_600, vec![16; 4]),
        (172_003, 6_553_600, vec![38, 26]),
        (102_400, 6_553_600, vec![64]),
        (409_554, 409_554, vec![16; 4]),
    ];
    for (page_cap, call_bytes, calls) in rows {
        let record = ShardRecord {
            page_cap: NonZeroU32::new(page_cap).unwrap(),
            ..record_of(64)
        };
        let store = seeded_with(record);
        let wide = Wide {
            call_bytes,
            ..Wide::over(&store, 64, 13)
        };
        let run = started_over(wide, &record, 0);
        let row = format!("a cap of {page_cap} at {call_bytes} bytes a call");
        assert_eq!(run.held(), Ok(all_fenced(run.session, 64)), "{row}");
        assert_eq!((&run.reads, &run.writes), (&calls, &calls), "{row}");
        assert_eq!(commits(&store, 64), vec![2; 64], "{row}");
    }
}

struct Table {
    units: u64,
    reserve: (u64, u64),
    asks: Vec<Option<u64>>,
    granted: Vec<bool>,
    left: Vec<bool>,
    running: usize,
}

struct Zone {
    table: Mutex<Table>,
    turns: Vec<Condvar>,
}

impl Zone {
    fn new(shards: usize, units: u64) -> Arc<Self> {
        Arc::new(Self {
            table: Mutex::new(Table {
                units,
                reserve: (units * 1_000_000, 0),
                asks: vec![None; shards],
                granted: vec![false; shards],
                left: vec![false; shards],
                running: shards,
            }),
            turns: (0..shards).map(|_| Condvar::new()).collect(),
        })
    }

    fn grant(&self, table: &mut Table) {
        if table.running != 0 {
            return;
        }
        let asking = (0..table.asks.len()).filter_map(|shard| Some((table.asks[shard]?, shard)));
        if let Some((_, shard)) = asking.min() {
            table.asks[shard] = None;
            table.granted[shard] = true;
            table.running = 1;
            self.turns[shard].notify_one();
        }
    }

    fn take(&self, shard: usize, at: u64, costs: &[u64]) -> Vec<bool> {
        let mut table = self.table.lock().unwrap();
        table.asks[shard] = Some(at);
        table.running -= 1;
        self.grant(&mut table);
        while !table.granted[shard] {
            table = self.turns[shard].wait(table).unwrap();
        }
        table.granted[shard] = false;
        let at = at.max(table.reserve.1);
        let mut admitted = Vec::with_capacity(costs.len());
        for &cost in costs {
            let cost = cost * 1_000_000;
            let (held, covered) = refilled(table.units, table.reserve, at, cost);
            table.reserve = (held - if covered { cost } else { 0 }, at);
            admitted.push(covered);
        }
        admitted
    }

    fn leave(&self, shard: usize) {
        let mut table = self.table.lock().unwrap();
        if !std::mem::replace(&mut table.left[shard], true) {
            table.running -= 1;
            self.grant(&mut table);
        }
    }
}

struct Seat(Arc<Zone>, usize);

impl Drop for Seat {
    fn drop(&mut self) {
        self.0.leave(self.1);
    }
}

struct Zoned {
    store: Shared,
    zone: Arc<Zone>,
    shard: usize,
    now: Rc<Cell<u64>>,
    page: u64,
}

impl Zoned {
    fn called(&self) {
        self.now.set(self.now.get() + 10_000);
    }
}

impl Store for Zoned {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.called();
        self.store.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.called();
        keys.iter().map(|key| self.store.read(key)).collect()
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.write_all(&[(*key, write.clone())]).remove(0)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.called();
        let cost = |key: &Key| match key {
            Key::Page(..) => self.page,
            _ => 0,
        };
        let costs: Vec<u64> = writes.iter().map(|(key, _)| cost(key)).collect();
        let admitted = self.zone.take(self.shard, self.now.get(), &costs);
        let written = writes
            .iter()
            .zip(admitted)
            .map(|((key, write), admitted)| match admitted {
                true => self.store.write(key, write),
                false => Outcome::Throttled,
            });
        written.collect()
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.now.set(self.now.get() + us);
        Some(self.now.get())
    }

    fn namespace(&self) -> Namespace {
        self.store.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.store.request_us()
    }
}

#[derive(Debug, Clone, Copy)]
struct Roll {
    owners: usize,
    units: u64,
    seed: u64,
    together: usize,
    together_us: u64,
    horizon_us: u64,
}

const TENURE_US: u64 = 303_000_000;

fn rolled(zone: &Arc<Zone>, shard: usize, roll: Roll, phase: u64) -> Vec<(u64, bool)> {
    let _seat = Seat(Arc::clone(zone), shard);
    let record = record_of(430);
    let store = seeded_with(record);
    let now = Rc::new(Cell::new(phase));
    let mut starts = Vec::new();
    let mut refused = 0_u32;
    for start in 0_u32.. {
        let begun = now.get();
        if begun >= roll.horizon_us {
            break;
        }
        let zoned = Zoned {
            store: store.clone(),
            zone: Arc::clone(zone),
            shard,
            now: Rc::clone(&now),
            page: 400,
        };
        let mut client = Client::open(zoned, MemLog::default()).unwrap();
        let session = session_at(record.generation.get(), start);
        let ended =
            Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
        let end = now.get();
        starts.push((end - begun, ended));
        if ended {
            refused = 0;
            let cut = roll.together_us;
            let rolls = shard < roll.together && end < cut && end + TENURE_US > cut;
            now.set(if rolls { cut } else { end + TENURE_US });
        } else {
            refused += 1;
            now.set(end + (BACKOFF_US << (refused - 1).min(16)).min(BACKOFF_CAP_US));
        }
    }
    starts
}

fn zone_starts(roll: Roll) -> Vec<(u64, bool)> {
    let zone = Zone::new(roll.owners, roll.units);
    let mut draws = SplitMix64::new(roll.seed);
    let phases: Vec<u64> = (0..roll.owners).map(|_| draws.below(TENURE_US)).collect();
    let threads: Vec<_> = (phases.into_iter().enumerate())
        .map(|(shard, phase)| {
            let zone = Arc::clone(&zone);
            std::thread::spawn(move || rolled(&zone, shard, roll, phase))
        })
        .collect();
    let starts = threads
        .into_iter()
        .flat_map(|thread| thread.join().unwrap());
    starts.collect()
}

fn lost(starts: &[(u64, bool)]) -> usize {
    starts.iter().filter(|(_, ended)| !ended).count()
}

fn longest(starts: &[(u64, bool)]) -> u64 {
    starts.iter().map(|&(us, _)| us).max().unwrap_or(0)
}

#[test]
fn four_owners_whose_starts_overlap_on_a_table_of_the_rule_for_one_start_end_every_start() {
    assert_eq!((430 * 400_u64).div_ceil(30) * 11 / 10, 6_307);
    let roll = Roll {
        owners: 4,
        units: 6_307,
        seed: 2,
        together: 0,
        together_us: 0,
        horizon_us: 3_030_000_000,
    };
    let starts = zone_starts(roll);
    assert_eq!(lost(&starts), 0, "of {} starts", starts.len());
    let alone = 430 * 400 * 1_000_000 / 6_307;
    assert!(longest(&starts) > FENCE_SPAN_US, "no two starts overlapped");
    assert!(longest(&starts) < 4 * alone + FENCE_SPAN_US, "{starts:?}");
    let cycles = (
        roll.horizon_us / (TENURE_US + 4 * alone),
        roll.horizon_us / TENURE_US + 1,
    );
    let most = 4 * cycles.1 as usize;
    assert!(
        (4 * cycles.0 as usize..=most).contains(&starts.len()),
        "{starts:?}"
    );
}

#[test]
fn forty_eight_owners_on_twice_their_rent_end_every_start_behind_ten_shards_that_restart_together()
{
    let rent = 48 * 430 * 400 * 1_000_000 / TENURE_US;
    assert_eq!((rent, 2 * rent), (27_247, 54_494));
    let roll = Roll {
        owners: 48,
        units: 54_494,
        seed: 5,
        together: 10,
        together_us: 1_000_000_000,
        horizon_us: 1_600_000_000,
    };
    let starts = zone_starts(roll);
    assert_eq!(lost(&starts), 0, "of {} starts", starts.len());
    assert!(longest(&starts) > FENCE_SPAN_US, "no start passed the span");
    assert!(
        longest(&starts) < 2 * RESTART_GRACE_US,
        "{}",
        longest(&starts)
    );
}

struct Beside {
    table: Metered,
    newer: Rc<RefCell<(Fencing, Client<Metered, MemLog>)>>,
    from_us: u64,
    calls: usize,
}

impl Beside {
    fn step(&self) {
        if self.table.now.get() < self.from_us {
            return;
        }
        let (fencing, client) = &mut *self.newer.borrow_mut();
        let unfenced = (0..fencing.pages().get()).filter(|&page| fencing.known(page).is_none());
        for page in unfenced.take(3).collect::<Vec<u16>>() {
            fencing
                .fence(client, page)
                .expect("the newer start is not withdrawn");
        }
    }
}

impl Store for Beside {
    fn read(&mut self, key: &Key) -> Result<Option<Item>, Unavailable> {
        self.table.read(key)
    }

    fn read_all(&mut self, keys: &[Key]) -> Vec<Result<Option<Item>, Unavailable>> {
        self.table.read_all(keys)
    }

    fn write(&mut self, key: &Key, write: &Write) -> Outcome {
        self.write_all(&[(*key, write.clone())]).remove(0)
    }

    fn write_all(&mut self, writes: &[(Key, Write)]) -> Vec<Outcome> {
        self.calls += 1;
        let ahead = !self.calls.is_multiple_of(4);
        if ahead {
            self.step();
        }
        let written = self.table.write_all(writes);
        if !ahead {
            self.step();
        }
        written
    }

    fn pause(&mut self, us: u64) -> Option<u64> {
        self.table.pause(us)
    }

    fn namespace(&self) -> Namespace {
        self.table.namespace()
    }

    fn request_us(&self) -> Option<u64> {
        self.table.request_us()
    }
}

#[test]
fn a_start_deposed_while_its_fence_gains_past_its_span_ends_at_the_newer_fence_and_every_page_reads_the_newer_session()
 {
    const FROM_US: u64 = 40_000_000;
    let record = record_of(1_024);
    let store = seeded_with(record);
    let table = Metered::over(&store, (4_000, 400), 10_000);
    let (older, newer) = (
        session_at(record.generation.get(), 0),
        session_at(record.generation.get(), 1),
    );
    assert!(older.get() < newer.get());
    let beside = Rc::new(RefCell::new((
        Fencing::new(&record, &newer, INTERVALS).unwrap(),
        Client::open(table.clone(), MemLog::default()).unwrap(),
    )));
    let deposed = Beside {
        table: table.clone(),
        newer: Rc::clone(&beside),
        from_us: FROM_US,
        calls: 0,
    };
    let mut client = Client::open(deposed, MemLog::default()).unwrap();
    let ended = Fencing::fenced(&mut client, &record, &older, INTERVALS, FENCE_ROUNDS);
    let ended_us = table.now.get();
    let under = |session: u64| {
        let fence = |page: &u16| crate::storage::store_tests::page(&store, *page).fence;
        (0..1_024).filter(|page| fence(page) == session).count()
    };
    let (left, taken) = (under(older.get()), under(newer.get()));
    let (fencing, client) = &mut *beside.borrow_mut();
    while !fencing.complete() {
        fencing
            .fence_all(client)
            .expect("the newer start is not withdrawn");
        table.now.set(table.now.get() + FENCE_WAIT_US);
    }
    assert!(
        matches!(
            ended,
            Err(FenceRefused::Fence(Withdraw::NewerFence { fence, .. })) if fence == newer.get()
        ),
        "{:?}",
        ended.map(|fencing| held(&fencing))
    );
    assert!(ended_us > FROM_US, "deposed at {ended_us}");
    assert!(
        left > 0 && taken > 0,
        "{left} pages of the older, {taken} of the newer"
    );
    assert_eq!(
        under(newer.get()),
        1_024,
        "{} under the older",
        under(older.get())
    );
    assert_eq!(held(fencing), all_fenced(newer.get(), 1_024));
}

fn told_of<S: Store>(
    client: &mut Client<S, MemLog>,
    record: &ShardRecord,
) -> (bool, Vec<(u64, u64)>) {
    let told = Arc::new(Mutex::new(Vec::new()));
    let tells = Arc::clone(&told);
    client.watch(Some(Box::new(move |begun, at| {
        tells.lock().unwrap().push((begun, at));
    })));
    let session = session_at(record.generation.get(), 0);
    let ended = Fencing::fenced(client, record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
    let told = told.lock().unwrap().clone();
    (ended, told)
}

#[test]
fn a_fence_tells_its_client_s_watch_of_a_fenced_page_within_each_second_at_a_store_class_with_a_clock_and_of_none_at_one_with_none()
 {
    const BEGUN_US: u64 = 7_000_000;
    let record = record_of(1_024);
    let store = seeded_with(record);
    let metered = Metered::over(&store, (4_000, 400), 10_000);
    metered.now.set(BEGUN_US);
    let mut clocked = Client::open(metered.clone(), MemLog::default()).unwrap();
    let (ended, told) = told_of(&mut clocked, &record);
    let end = metered.now.get();
    assert!(
        ended && end > BEGUN_US + 3 * FENCE_SPAN_US,
        "ended at {end}"
    );
    assert!(told.iter().all(|&(begun, _)| begun == BEGUN_US), "{told:?}");
    let first_pass = 2 * (1_024 / 16) * 10_000;
    assert_eq!(told[0].1, BEGUN_US + first_pass, "{:?}", told[0]);
    let gaps = told.windows(2).map(|pair| pair[1].1 - pair[0].1);
    assert!(gaps.clone().all(|gap| gap > 0), "{told:?}");
    assert!(gaps.max().unwrap() < 1_000_000, "{told:?}");
    assert!(end - told[told.len() - 1].1 < 1_000_000, "{told:?}");

    let record = record_of(2);
    let store = seeded_with(record);
    schedule(&store, &[Arm::Pass, Arm::Unavailable]);
    let (ended, told) = told_of(&mut client(&store), &record);
    assert!(ended);
    assert_eq!(commits(&store, 2), [2, 2]);
    assert_eq!(told, []);
}

pub(crate) fn watched_start(pages: u16, table: (u64, u64), watch: Watch) -> (bool, u64) {
    let record = record_of(pages);
    let store = seeded_with(record);
    let metered = Metered::over(&store, table, 10_000);
    let mut client = Client::open(metered.clone(), MemLog::default()).unwrap();
    client.watch(Some(watch));
    let session = session_at(record.generation.get(), 0);
    let ended = Fencing::fenced(&mut client, &record, &session, INTERVALS, FENCE_ROUNDS).is_ok();
    (ended, metered.now.get())
}
