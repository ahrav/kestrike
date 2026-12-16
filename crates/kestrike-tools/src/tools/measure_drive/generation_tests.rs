//! The driver compiled a second time beside a `content` that records what it generates.
//! `closed.rs`, `driver.rs` and `steady.rs` are loaded by `#[path]` as they stand, the way a program
//! outside this crate compiles the driver's own files, beside the siblings they name. The sibling
//! `content` is the crate's own behind a record of each key it generates, so a case counts the
//! generations of a fill's content: one for a fill, however many turns the fill waits for its
//! admission and whatever hits the driver compares meanwhile.

use std::collections::BTreeMap;

use super::{Admission, Client, Decided, Decision, StandIn};
use super::{client, samples, span_tests, tape};

mod content {
    use std::cell::RefCell;

    pub(super) use super::super::content::difference;

    thread_local! {
        /// The key of each content this thread's driver generated.
        pub(super) static GENERATED: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    }

    /// The crate's generator behind a record of the key.
    pub(super) fn fill(out: &mut Vec<u8>, key: u64, bytes: usize) {
        GENERATED.with_borrow_mut(|keys| keys.push(key));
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

/// The count of contents the driver has generated for new keys.
fn generated_for_new_keys() -> usize {
    let new = |keys: &Vec<u64>| keys.iter().filter(|key| **key >= LOADED).count();
    content::GENERATED.with_borrow(new)
}

/// The stand-in behind a client that answers `busy` to each PUT of a new key until its clock reads
/// `open_us`. Where it admits the first such PUT it records the misses it has handed over and the
/// contents the driver has generated for new keys by then.
struct Shut {
    inner: StandIn,
    open_us: u64,
    misses: usize,
    /// The PUTs answered `busy`, and the hits handed over while a fill waited.
    busy: usize,
    hits: usize,
    opened: Option<(usize, usize)>,
}

impl Client for Shut {
    fn get(&mut self, token: u64, key: u64) -> Admission {
        self.inner.get(token, key)
    }

    fn put(&mut self, token: u64, key: u64, metadata: &[u8], body: &[u8]) -> Admission {
        if key >= LOADED && self.inner.now_us() < self.open_us {
            self.busy += 1;
            return Admission::Busy;
        }
        if key >= LOADED && self.opened.is_none() {
            self.opened = Some((self.misses, generated_for_new_keys()));
        }
        self.inner.put(token, key, metadata, body)
    }

    fn poll(&mut self, decided: &mut Vec<Decided>) {
        let before = decided.len();
        self.inner.poll(decided);
        let waits = self.misses > 0 && self.opened.is_none();
        for one in &decided[before..] {
            match one.decision {
                Decision::Miss => self.misses += 1,
                Decision::Hit { .. } if waits => self.hits += 1,
                _ => {}
            }
        }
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

#[test]
fn a_fill_that_waits_for_admission_generates_its_content_once() {
    content::GENERATED.with_borrow_mut(Vec::clear);
    // The client takes no fill of a new key for three quarters of the steady phase's two seconds,
    // so several fills wait at once while the driver compares the hits of the requests between
    // them.
    let mut client = Shut {
        inner: StandIn::default(),
        open_us: 1_500_000,
        misses: 0,
        busy: 0,
        hits: 0,
        opened: None,
    };
    let ended = driver::drive(&mut client, &span_tests::tape(), &mut Vec::new());
    assert!(ended.is_ok(), "{ended:?}");
    let (waited, generated) = client
        .opened
        .expect("the client admitted a fill of a new key");
    let (busy, hits) = (client.busy, client.hits);
    assert!(waited >= 2, "{waited} fills waited at once");
    assert!(
        busy > waited && hits >= waited,
        "{busy} offers and {hits} hits"
    );
    assert_eq!(generated, waited, "a fill that waits generates once");
}
