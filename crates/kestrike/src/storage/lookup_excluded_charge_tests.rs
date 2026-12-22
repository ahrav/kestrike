//! A lookup attempt prepays the whole scan bound whether or not the chain summary spared the
//! scan. Every run builds one indexed storage of eight slots and one shard at chain depth `D`,
//! for each `D` of `DEPTHS`, under the seam `by_nibbles`: a key's first byte chooses its base
//! bucket by the high nibble and its tag by both nibbles, and every key keeps its own
//! fingerprint. The run publishes one key and looks four absent keys up, each with its own
//! counted `WorkBudget` and with the storage probe counting loads:
//!
//! - `Probe::OtherTag`: the published key's base bucket, a tag the chain's summary excludes;
//!
//! - `Probe::EmptyChain`: a base bucket that holds no key, whose summary excludes every tag;
//!
//! - `Probe::SameTag`: the published key's base bucket and tag and another fingerprint, so the
//!   lookup scans the chain and examines the published key as its one candidate;
//!
//! - the published key itself, after the others, as the premise that it is served.
//!
//! The premises are read from the routes the storage derives (`Storage::route`) and from
//! `index::excludes` over `index::summary_bits` of the one published tag, never from a lookup.
//!
//! The expected charge is the test's own arithmetic over the module documentation of
//! `storage::lookup`: the guard bundle's three comparisons and three updates, one hash step,
//! the scan bound of `1 + D` visits and `14 (1 + D) + 2` comparisons, and the absence bracket's
//! two comparisons; a scanned candidate adds its identity check and its fingerprint comparison.
//! Both excluded lookups end `Missing` with exactly that charge at every depth, and each loaded
//! fewer words than the scanned lookup by the one bucket line and the candidate's two
//! validation reads. The scanned lookup ends `Missing` with the same bound and its candidate's
//! two comparisons. An allowance of `LOOKUPS` times the excluded lookup's charge funds
//! `LOOKUPS` excluded lookups and is then empty: the next lookup under it is `Contended`.
//!
//! Each run decides what it saw into plain values, lets the fixtures go, and the test asserts
//! last.

use super::budget::{WorkBudget, WorkCounters};
use super::lookup::{GUARD_STEPS, LookupError};
use super::lookup_tests::ticks;
use super::owner::Storage;
use super::probe;
use super::publish_tests::{RETRIES, TRIES, budget, index_config, install_seam, storage};
use super::test_platform::TestPlatform;
use crate::index::{Key, PAIRS, excludes, summary_bits};

/// The chain depths the runs configure.
const DEPTHS: [usize; 3] = [1, 2, 3];
/// The guard bundle's comparisons and its updates.
const GUARD: (usize, usize) = (3, 3);
/// The hash pass.
const HASH: usize = 1;
/// The bracket that confirms absence: the cutoff read and the sequence again.
const ABSENCE: usize = 2;
/// A scanned candidate's identity check and fingerprint comparison.
const CANDIDATE: usize = 2;
/// The steps every measured lookup may spend, above any charge here.
const ALLOWANCE: usize = 1 << 12;
/// The lookups the allowance test funds.
const LOOKUPS: usize = 5;

/// The absent keys a run looks up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Probe {
    OtherTag,
    EmptyChain,
    SameTag,
}

/// The published key: base bucket 1, both nibbles 1.
fn published() -> Key {
    [0x11; 32]
}

/// `probe`'s absent key.
fn absent(probe: Probe) -> Key {
    match probe {
        Probe::OtherTag => [0x12; 32],
        Probe::EmptyChain => [0x21; 32],
        Probe::SameTag => {
            let mut key = published();
            key[31] = 0x12;
            key
        }
    }
}

/// A seam that gives a key its base bucket from its first byte's high nibble, in the word's low
/// bits, and sets the low nibble in bits 12 to 15, inside the tag, so two keys sharing the high
/// nibble share a base bucket and two sharing the first byte share a tag as well. Bits 32 to 47
/// hold a position-weighted sum of the key's bytes, so keys differing in one byte differ in their
/// fingerprints, and the word stays below the route's reduction, in shard zero.
fn by_nibbles(key: &Key) -> u64 {
    let spread = key.iter().zip(1u64..).fold(0u64, |sum, (&byte, position)| {
        sum.wrapping_add(u64::from(byte) * (2 * position - 1))
    });
    u64::from(key[0] >> 4) | u64::from(key[0] & 0xF) << 12 | (spread & 0xFFFF) << 32
}

/// The scan bound at depth `depth`: its visits and its comparisons.
fn bound(depth: usize) -> (usize, usize) {
    (1 + depth, PAIRS * (1 + depth) + 2)
}

#[unit_fixture]
/// The charge of a `Missing` lookup at depth `depth` that examined `candidates` candidates.
fn missing(depth: usize, candidates: usize) -> WorkCounters {
    let (visits, comparisons) = bound(depth);
    WorkCounters {
        comparisons: GUARD.0 + comparisons + CANDIDATE * candidates + ABSENCE,
        coordination_attempts: 0,
        visits,
        updates: GUARD.1,
        hashes: HASH,
    }
}

/// The steps a charge sums to.
fn steps(charge: WorkCounters) -> usize {
    charge.comparisons
        + charge.coordination_attempts
        + charge.visits
        + charge.updates
        + charge.hashes
}

/// A storage of eight slots and one shard at chain depth `depth` under `by_nibbles`, holding the
/// published key.
fn ready(depth: usize) -> Result<Storage<TestPlatform>, String> {
    let limits = [8usize];
    let mut storage = storage(8, &index_config(&limits, (1, 1), depth));
    install_seam(&mut storage, by_nibbles);
    let mut allocation = storage
        .reserve(Some(4), Some(20), &mut budget())
        .map_err(|error| format!("depth {depth}, the reservation: {error:?}"))?;
    allocation.mark_written();
    let completed = allocation
        .complete(published(), u64::MAX, &mut budget())
        .map_err(|(_, error)| format!("depth {depth}, the completion: {error:?}"))?;
    let outcome = completed
        .publish(TRIES, &mut budget())
        .map(|_| ())
        .map_err(|(_, error)| format!("depth {depth}, the publication: {error:?}"));
    // The one sample the lookup of the published key takes, before its deadline.
    ticks(&storage, &[Some(1)]);
    outcome.map(|()| storage)
}

/// Where the storage routes a key: its base bucket, its tag and its fingerprint.
type Routed = (usize, u16, u64);

fn routed(storage: &Storage<TestPlatform>, key: &Key) -> Result<Routed, String> {
    let route = storage.route(key).ok_or("the storage routes no key")?;
    Ok((route.bucket(), route.tag(), route.fingerprint()))
}

/// What one lookup ended as and what it was charged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Paid {
    /// The lookup's refusal; `None` for a lease.
    ended: Option<LookupError>,
    /// The budget's counters after the lookup, from zero.
    charge: WorkCounters,
    /// The steps the budget lost.
    spent: usize,
    /// The loads the storage probe counted during the lookup.
    loads: usize,
}

/// What one run at one depth saw.
#[derive(Debug)]
struct Seen {
    depth: usize,
    /// The published key's route.
    home: Routed,
    /// Each absent key's route, in `PROBES` order.
    routes: [Routed; 3],
    /// Each absent key's lookup, in `PROBES` order.
    paid: [Paid; 3],
    /// The lookup of the published key after them.
    served: Paid,
}

const PROBES: [Probe; 3] = [Probe::OtherTag, Probe::EmptyChain, Probe::SameTag];

impl Seen {
    #[unit_fixture]
    fn route(&self, probe: Probe) -> Routed {
        self.routes[PROBES.iter().position(|&p| p == probe).expect("a probe")]
    }

    #[unit_fixture]
    fn paid(&self, probe: Probe) -> Paid {
        self.paid[PROBES.iter().position(|&p| p == probe).expect("a probe")]
    }
}

/// One lookup of `key` under its own counted budget of `ALLOWANCE` steps, with the probe counting.
fn measured(reader: &mut super::Registration<'_, TestPlatform>, key: &Key) -> Paid {
    let mut spent = WorkBudget::new(ALLOWANCE);
    probe::arm();
    let ended = reader.lookup(key, RETRIES, &mut spent).err();
    let loads = probe::counts().loads;
    probe::disarm();
    Paid {
        ended,
        charge: spent.counters(),
        spent: ALLOWANCE - spent.remaining(),
        loads,
    }
}

/// Builds the storage at `depth`, reads the routes and looks every key up once.
fn run(depth: usize) -> Result<Seen, String> {
    let storage = ready(depth)?;
    let home = routed(&storage, &published())?;
    let mut routes = [home; 3];
    for (route, probe) in routes.iter_mut().zip(PROBES) {
        *route = routed(&storage, &absent(probe))?;
    }
    let mut reader = storage
        .register()
        .map_err(|error| format!("depth {depth}, the registration: {error:?}"))?;
    let paid = PROBES.map(|probe| measured(&mut reader, &absent(probe)));
    let served = measured(&mut reader, &published());
    drop(reader);
    Ok(Seen {
        depth,
        home,
        routes,
        paid,
        served,
    })
}

#[unit_fixture]
/// Asserts the premises of a run: the published key is served, the same-tag key shares its base
/// bucket and tag under another fingerprint, the other-tag key shares its base bucket under a tag
/// the chain's summary excludes, and the empty chain's key has another base bucket.
fn assert_premises(seen: &Seen) {
    let depth = seen.depth;
    assert_eq!(
        GUARD.0 + GUARD.1,
        GUARD_STEPS,
        "premise: the guard bundle's steps"
    );
    assert_eq!(
        seen.served.ended, None,
        "depth {depth}, premise: the published key is served"
    );
    let (bucket, tag, fingerprint) = seen.home;
    let summary = summary_bits(tag);
    let same = seen.route(Probe::SameTag);
    assert_eq!(
        (same.0, same.1),
        (bucket, tag),
        "depth {depth}, premise: the same-tag key shares the published key's base bucket and tag"
    );
    assert_ne!(
        same.2, fingerprint,
        "depth {depth}, premise: the same-tag key has its own fingerprint"
    );
    assert!(
        !excludes(summary, same.1),
        "depth {depth}, premise: the chain's summary includes the published tag"
    );
    let other = seen.route(Probe::OtherTag);
    assert_eq!(
        other.0, bucket,
        "depth {depth}, premise: the other-tag key shares the published key's base bucket"
    );
    assert!(
        excludes(summary, other.1),
        "depth {depth}, premise: the summary of a chain holding the one tag {tag:#x} excludes the \
         tag {:#x}",
        other.1
    );
    let empty = seen.route(Probe::EmptyChain);
    assert_ne!(
        empty.0, bucket,
        "depth {depth}, premise: the empty chain's key has another base bucket"
    );
    assert!(
        excludes(0, empty.1),
        "depth {depth}, premise: an empty chain's summary excludes the tag {:#x}",
        empty.1
    );
}

#[test]
fn a_lookup_the_summary_excludes_pays_the_whole_scan_bound_and_ends_missing() {
    let seen: Vec<Seen> = DEPTHS
        .iter()
        .map(|&depth| run(depth).expect("the steps ran"))
        .collect();
    for seen in &seen {
        let depth = seen.depth;
        assert_premises(seen);
        let expected = missing(depth, 0);
        let scanned = seen.paid(Probe::SameTag);
        for probe in [Probe::OtherTag, Probe::EmptyChain] {
            let paid = seen.paid(probe);
            assert_eq!(
                paid.ended,
                Some(LookupError::Missing),
                "depth {depth}, {probe:?}: a lookup whose tag the summary excludes ends \
                 Missing"
            );
            assert_eq!(
                paid.charge,
                expected,
                "depth {depth}, {probe:?}: the bound is charged whole whether or not the \
                 summary spared the scan: {} visits and {} comparisons beside the guard bundle, \
                 the hash step and the absence bracket",
                bound(depth).0,
                bound(depth).1
            );
            assert_eq!(
                paid.spent,
                steps(expected),
                "depth {depth}, {probe:?}: the budget lost the charge its counters hold"
            );
            assert_eq!(
                paid.loads + 1 + CANDIDATE,
                scanned.loads,
                "depth {depth}, {probe:?}: the excluded lookup loaded no bucket line: it made the \
                 scanned lookup's loads less the one bucket read and the candidate's two"
            );
        }
        assert_eq!(
            seen.paid(Probe::OtherTag),
            seen.paid(Probe::EmptyChain),
            "depth {depth}: an exclusion costs the same in an occupied chain and in an empty one"
        );
    }
}

#[test]
fn a_lookup_that_scans_a_chain_holding_another_key_pays_the_same_bound() {
    let seen: Vec<Seen> = DEPTHS
        .iter()
        .map(|&depth| run(depth).expect("the steps ran"))
        .collect();
    for seen in &seen {
        let depth = seen.depth;
        assert_premises(seen);
        let paid = seen.paid(Probe::SameTag);
        assert_eq!(
            paid.ended,
            Some(LookupError::Missing),
            "depth {depth}: a lookup that scanned a chain holding another key ends Missing"
        );
        assert_eq!(
            paid.charge,
            missing(depth, 1),
            "depth {depth}: the scanned lookup pays the same bound and its one candidate's \
             identity check and fingerprint comparison"
        );
        assert_eq!(
            paid.spent,
            steps(missing(depth, 1)),
            "depth {depth}: the budget lost the charge its counters hold"
        );
    }
}

/// What the allowance test saw at one depth.
#[derive(Debug)]
struct Funded {
    depth: usize,
    /// Each funded lookup's refusal and the steps the shared budget had left after it.
    lookups: Vec<(Option<LookupError>, usize)>,
    /// The refusal of the lookup after them, and the budget's counters after it.
    beyond: (Option<LookupError>, WorkCounters),
}

#[unit_fixture]
/// Looks the empty chain's key up `LOOKUPS` times, and once more, under one budget of `LOOKUPS`
/// times the excluded lookup's charge.
fn funded(depth: usize) -> Result<Funded, String> {
    let storage = ready(depth)?;
    let key = absent(Probe::EmptyChain);
    let mut reader = storage
        .register()
        .map_err(|error| format!("depth {depth}, the registration: {error:?}"))?;
    let mut shared = WorkBudget::new(LOOKUPS * steps(missing(depth, 0)));
    let lookups = (0..LOOKUPS)
        .map(|_| {
            let ended = reader.lookup(&key, RETRIES, &mut shared).err();
            (ended, shared.remaining())
        })
        .collect();
    let ended = reader.lookup(&key, RETRIES, &mut shared).err();
    let beyond = (ended, shared.counters());
    drop(reader);
    Ok(Funded {
        depth,
        lookups,
        beyond,
    })
}

#[test]
fn an_allowance_funds_one_excluded_lookup_for_each_whole_scan_bound_it_holds() {
    let seen: Vec<Funded> = DEPTHS
        .iter()
        .map(|&depth| funded(depth).expect("the steps ran"))
        .collect();
    for seen in &seen {
        let depth = seen.depth;
        let charge = missing(depth, 0);
        let each = steps(charge);
        let expected: Vec<(Option<LookupError>, usize)> = (1..=LOOKUPS)
            .map(|done| (Some(LookupError::Missing), (LOOKUPS - done) * each))
            .collect();
        assert_eq!(
            seen.lookups, expected,
            "depth {depth}: each excluded lookup ends Missing and debits the guard \
             bundle, the hash step, the whole scan bound and the absence bracket, {each} steps"
        );
        let all = WorkCounters {
            comparisons: LOOKUPS * charge.comparisons,
            coordination_attempts: 0,
            visits: LOOKUPS * charge.visits,
            updates: LOOKUPS * charge.updates,
            hashes: LOOKUPS * charge.hashes,
        };
        assert_eq!(
            seen.beyond,
            (Some(LookupError::Contended), all),
            "depth {depth}: the allowance is spent after {LOOKUPS} excluded lookups, so \
             the next one is refused Contended and charged nothing"
        );
    }
}
