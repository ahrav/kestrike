//! The driver compiled a second time beside a `content` that records what it generates.
//! `closed.rs`, `driver.rs` and `steady.rs` are loaded by `#[path]` as they stand, the way a program
//! outside this crate compiles the driver's own files, beside the siblings they name. The sibling
//! `content` is the crate's own behind a record of each key it generates, so a case counts the
//! generations of a fill's content: one for a fill, at its first offer, however many turns the
//! fill waits for its admission and whatever hits the driver compares meanwhile.

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::ops::Range;

use super::{Admission, Client, Decided, Decision, StandIn};
use super::{client, samples, span_tests, tape};

/// What the driver of this thread did with content, in its order: the key of each content it
/// generated and of each PUT of a new key it offered.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Event {
    Generated(u64),
    Put(u64),
}

thread_local! {
    static TRACE: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

mod content {
    pub(super) use super::super::content::difference;
    use super::{Event, TRACE};

    /// The crate's generator behind a record of the key.
    pub(super) fn fill(out: &mut Vec<u8>, key: u64, bytes: usize) {
        TRACE.with_borrow_mut(|trace| trace.push(Event::Generated(key)));
        super::super::content::fill(out, key, bytes);
    }
}

#[allow(clippy::duplicate_mod)]
#[path = "closed.rs"]
mod closed;
#[allow(clippy::duplicate_mod)]
#[path = "driver.rs"]
mod driver;
#[allow(clippy::duplicate_mod)]
#[path = "steady.rs"]
mod steady;

/// The keys of the load of the cases' workload. A key from here on is new: its GET misses until
/// its fill is published, and its PUT is a steady fill.
const LOADED: u64 = 12;

/// The count of contents the driver has generated for the keys `of` takes.
fn generated(of: impl Fn(u64) -> bool) -> usize {
    let counted = |event: &&Event| matches!(event, Event::Generated(key) if of(*key));
    TRACE.with_borrow(|trace| trace.iter().filter(counted).count())
}

fn new(key: u64) -> bool {
    key >= LOADED
}

/// The stand-in behind a client that holds fills back and makes one turn long.
#[derive(Default)]
struct Shut {
    inner: StandIn,
    /// The offers of the PUT of key 0, the load's first fill, that are answered `busy`.
    busy_load: usize,
    /// Each PUT of a new key is answered `busy` until the clock reads this.
    open_us: u64,
    /// A turn that takes the clock into this span lasts until the span's end, so every request
    /// that comes due meanwhile is offered in one pass behind it.
    long_us: Range<u64>,
    /// The misses handed over, and the most of them in one turn.
    misses: usize,
    together: usize,
    /// The PUTs of new keys answered `busy`, and the hits handed over while a fill waited.
    busy: usize,
    hits: usize,
    /// The contents generated for key 0 where its PUT was admitted.
    loaded: Option<usize>,
    /// The misses handed over and the contents generated for new keys, read in the first turn
    /// behind `open_us`: every fill that waited has been offered and admitted by then.
    opened: Option<(usize, usize)>,
}

impl Client for Shut {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        if key == 0 && self.loaded.is_none() {
            if self.busy_load > 0 {
                self.busy_load -= 1;
                return Admission::Busy;
            }
            self.loaded = Some(generated(|key| key == 0));
        }
        if new(key) {
            TRACE.with_borrow_mut(|trace| trace.push(Event::Put(key)));
            if self.inner.now_us() < self.open_us {
                self.busy += 1;
                return Admission::Busy;
            }
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        if self.inner.now_us() >= self.open_us && self.opened.is_none() {
            self.opened = Some((self.misses, generated(new)));
        }
        let before = decided.len();
        self.inner.poll(decided);
        while self.long_us.contains(&self.inner.now_us()) {
            self.inner.poll(decided);
        }
        let waits = self.misses > 0 && self.opened.is_none();
        let fresh = &decided[before..];
        let missed = |one: &&Decided| one.decision == Decision::Miss;
        let hit = |one: &&Decided| matches!(one.decision, Decision::Hit { .. });
        self.misses += fresh.iter().filter(missed).count();
        self.together = self.together.max(fresh.iter().filter(missed).count());
        self.hits += usize::from(waits) * fresh.iter().filter(hit).count();
    }

    fn members(&self) -> BTreeMap<String, u64> {
        self.inner.members()
    }

    fn now_us(&self) -> u64 {
        self.inner.now_us()
    }

    fn unix_us(&self) -> u64 {
        self.inner.unix_us()
    }
}

fn runs(mut client: Shut) -> (Shut, Vec<Event>) {
    TRACE.with_borrow_mut(Vec::clear);
    let ended = driver::drive(&mut client, &span_tests::tape(), &mut Vec::new());
    assert!(ended.is_ok(), "{ended:?}");
    (client, TRACE.take())
}

#[test]
fn a_fill_that_waits_for_admission_generates_its_content_once() {
    // The client answers the load's first PUT `busy` three times, and takes no fill of a new key
    // for three quarters of the steady phase's two seconds, so several fills wait at once while
    // the driver compares the hits of the requests between them.
    let (client, _) = runs(Shut {
        busy_load: 3,
        open_us: 1_500_000,
        ..Shut::default()
    });
    assert_eq!(client.loaded, Some(1), "the load's fill generates once");
    let (waited, generated) = client
        .opened
        .expect("the client took the fills of new keys");
    let (busy, hits) = (client.busy, client.hits);
    assert!(waited >= 2, "{waited} fills waited at once");
    assert!(
        busy > waited && hits >= waited,
        "{busy} offers and {hits} hits"
    );
    assert_eq!(generated, waited, "a fill that waits generates once");
}

#[test]
fn each_fill_generates_its_content_at_its_own_first_offer() {
    // One turn lasts from a tenth of a second to 1.2 seconds, so the misses of the requests that
    // came due meanwhile reach the driver in one turn, and the client admits each fill at once.
    let (client, trace) = runs(Shut {
        long_us: 100_000..1_200_000,
        ..Shut::default()
    });
    assert!(client.together >= 2, "{} misses in a turn", client.together);
    // Directly ahead of each PUT the driver generated that fill's content: a fill behind it in
    // the pass is generated behind this PUT, so one buffer serves them all.
    let offered = trace
        .windows(2)
        .filter(|pair| matches!(pair[1], Event::Put(_)));
    let offered: Vec<&[Event]> = offered.collect();
    assert!(offered.len() >= 2, "{offered:?}");
    for pair in offered {
        if let Event::Put(key) = pair[1] {
            assert_eq!(pair[0], Event::Generated(key), "ahead of the PUT of {key}");
        }
    }
}
