//! How far ahead the lookup preparation hashes on each mechanism. On x86_64 with `avx512f` and `vpclmulqdq`
//! a full group of eight keys takes the AVX-512 pass, and every other case takes one scalar pass per key;
//! the preparation supports widths 1 and 8. So `Preparation` hashes ahead one key at a time on the scalar
//! mechanism and a whole group of eight only on an AVX-512 mechanism.
//!
//! The tests run the production `Preparation` over a production indexed storage whose hasher is keyed with
//! a fixed pair and set to one mechanism of `Lanes::available()`. The window holds seventeen distinct keys, so
//! it spans two full groups of eight and a final group of one. The run primes the window, then for each
//! position takes the position's lookup context and advances, as a batch lookup does. Around `prime` and around
//! each `advance` it reads three thread-local counters of the index: route derivations (`DERIVATIONS`), runs of
//! the AVX-512 kernel (`VECTOR_PASSES`) and scalar passes of the multi-key entry (`SCALAR_PASSES`).
//!
//! The expected counts are written in numbers for each mechanism. None is computed from `Lanes::width()` or
//! `KeyHasher::lane_width()`, which a defect in the widths would change with the code under test.
//!
//! - Scalar mechanism, the first `available()` returns and present on every CPU: `prime` derives exactly 8
//!   routes (`DEPTH`), the advance at each of positions 0 through 8 derives exactly one more (positions 8
//!   through 16), each later advance derives none, and no multi-key pass of either kind runs.
//! - AVX-512 mechanism, when this CPU has one: `prime` derives 8 routes in one vector pass, the advance at
//!   position 0 derives the next 8 in one vector pass, the advance at position 8 derives the final key in one
//!   scalar pass, and every other advance derives none.
//! - On both, every route taken equals `Storage::route` of its key, and the window is derived once: 17
//!   derivations in all.
//!
//! The AVX-512 test is the sibling of the scalar test: the same steps over the same window on the mechanism that
//! does hash a group at once. On a CPU without `avx512f` and `vpclmulqdq` it has no mechanism to run, says so
//! on standard error and passes; it then shows nothing, and the scalar test alone holds the rule.
//!
//! Each run reads its result into plain values and lets its fixtures go before a test asserts, so a failure
//! ends in the test's own result line.

use std::cell::Cell;

use super::prepare::{DEPTH, Preparation};
use super::publish_tests::{index_config, storage};
use crate::index::{DERIVATIONS, Key, KeyHasher, Lanes, SCALAR_PASSES, VECTOR_PASSES};

/// Keys in the window: two full groups of eight and a final group of one.
const WINDOW: usize = 17;

/// What one step added to the three counters: route derivations, runs of the AVX-512 kernel, and scalar
/// passes of the multi-key entry.
type Step = (usize, usize, usize);

/// What one run over the window observed.
struct Observed {
    /// The counters `prime` added.
    prime: Step,
    /// The counters the advance at each window position added, in position order.
    advances: Vec<Step>,
    /// Window positions whose taken route was not `Storage::route` of the position's key.
    wrong_routes: Vec<usize>,
}

/// Seventeen distinct keys, each nonzero in bytes of its own.
fn window() -> Vec<Key> {
    (0..WINDOW)
        .map(|n| {
            let mut key = [0u8; 32];
            let n = u8::try_from(n).unwrap();
            key[usize::from(n)] = 0x80 | n;
            key[31 - usize::from(n)] ^= n.wrapping_mul(37).wrapping_add(1);
            key
        })
        .collect()
}

fn counters() -> Step {
    (
        DERIVATIONS.with(Cell::get),
        VECTOR_PASSES.with(Cell::get),
        SCALAR_PASSES.with(Cell::get),
    )
}

fn since(before: Step) -> Step {
    let now = counters();
    (now.0 - before.0, now.1 - before.1, now.2 - before.2)
}

/// Primes the window on a storage that hashes with `lanes`, then takes and advances at every position. The
/// storage and the preparation end with this call; the caller asserts on the plain values returned.
fn run(lanes: Lanes) -> Observed {
    let keys = window();
    let mut storage = storage(32, &index_config(&[16usize, 16], (1, 1), 1));
    storage.install_hasher(
        KeyHasher::with_key_pair(0x0706_0504_0302_0100, 0x0f0e_0d0c_0b0a_0908).with_lanes(lanes),
    );
    // The expected routes are derived first, outside the counted steps: `Storage::route` counts a derivation.
    let expected: Vec<_> = keys.iter().map(|key| storage.route(key)).collect();
    let mut preparation = Preparation::new(&storage);

    let before = counters();
    preparation.prime(&keys, 0);
    let prime = since(before);

    let mut advances = Vec::with_capacity(keys.len());
    let mut wrong_routes = Vec::new();
    for (position, key) in keys.iter().enumerate() {
        let taken = preparation.take(position, key).route();
        if taken.is_none() || taken != expected[position] {
            wrong_routes.push(position);
        }
        let before = counters();
        preparation.advance(&keys, position);
        advances.push(since(before));
    }
    Observed {
        prime,
        advances,
        wrong_routes,
    }
}

#[unit_fixture]
/// The sum of every step of a run.
fn total(observed: &Observed) -> Step {
    observed.advances.iter().fold(observed.prime, |sum, step| {
        (sum.0 + step.0, sum.1 + step.1, sum.2 + step.2)
    })
}

/// On the scalar mechanism the preparation hashes ahead one key at a time: `prime` derives the first eight
/// routes, each advance derives the one route eight positions ahead while the window has one, and no multi-key
/// pass runs. A preparation that hashed a group ahead on this mechanism would derive eight routes at the
/// advance of position 0 and count eight scalar passes of the multi-key entry.
#[test]
fn the_scalar_mechanism_hashes_ahead_one_key_at_a_time() {
    // Premises: the window and the lookahead depth the numbers below are written for.
    assert_eq!(
        window().len(),
        17,
        "premise: the window holds seventeen keys"
    );
    assert_eq!(DEPTH, 8, "premise: the lookahead depth is eight");
    let scalar = Lanes::available()[0];

    let observed = run(scalar);

    assert_eq!(
        observed.wrong_routes,
        Vec::<usize>::new(),
        "every route taken is Storage::route of its key"
    );
    assert_eq!(
        observed.prime,
        (8, 0, 0),
        "prime derives exactly eight routes on the scalar mechanism, through no multi-key pass"
    );
    // Positions 0 through 8 each derive one route, for positions 8 through 16; positions 9 through 16 have
    // no key eight positions ahead.
    let expected: Vec<Step> = vec![
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (1, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
        (0, 0, 0),
    ];
    assert_eq!(
        observed.advances, expected,
        "each advance derives exactly one route on the scalar mechanism, through no multi-key pass"
    );
    assert_eq!(
        total(&observed),
        (17, 0, 0),
        "the window's seventeen keys are each derived once"
    );
}

/// On an AVX-512 mechanism the same steps over the same window derive in whole groups of eight: one vector
/// pass for the first group at `prime`, one for the second group at the advance of position 0, and one scalar
/// pass for the final group of one key at the advance of position 8. A CPU without `avx512f` and `vpclmulqdq`
/// has no such mechanism; the test then says so and shows nothing.
#[test]
fn an_avx512_mechanism_hashes_ahead_a_group_of_eight() {
    assert_eq!(DEPTH, 8, "premise: the lookahead depth is eight");
    let mechanisms = Lanes::available();
    let wide = &mechanisms[1..];
    if wide.is_empty() {
        eprintln!("group of eight unreached: this CPU runs the scalar mechanism alone");
    }

    let observed: Vec<Observed> = wide.iter().map(|lanes| run(*lanes)).collect();

    for observed in &observed {
        assert_eq!(
            observed.wrong_routes,
            Vec::<usize>::new(),
            "every route taken is Storage::route of its key"
        );
        assert_eq!(
            observed.prime,
            (8, 1, 0),
            "prime derives the first group of eight in one vector pass"
        );
        let expected: Vec<Step> = vec![
            (8, 1, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (1, 0, 1),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
            (0, 0, 0),
        ];
        assert_eq!(
            observed.advances, expected,
            "the second group of eight takes one vector pass and the final key one scalar pass"
        );
        assert_eq!(
            total(observed),
            (17, 2, 1),
            "the window's seventeen keys are each derived once"
        );
    }
}
