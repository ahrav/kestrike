//! Prepared and key-only lookups return the same result even when the
//! bucket changes after lookahead reads it.
//!
//! The storage hashes with the `one_chain` seam of `publish_tests`: keys
//! whose first bytes share a high nibble share one base bucket and one tag
//! and keep their own fingerprints.

use std::sync::atomic::Ordering;

use super::AllocationId;
use super::attempt_tests::invalidate;
use super::evict_tests::{drain, ready};
use super::lookup::LookupError;
use super::lookup_tests::{body, key, lookup, publish, remove, reserved};
use super::owner::Storage;
use super::placed_claim_hint_tests::logged;
use super::prepare::{Preparation, PreparedLookup};
use super::prepare_tests::{bucket_lines, search_start, slot_lines, summary_line};
use super::publish_tests::{RETRIES, budget, install_seam, one_chain, refs};
use super::test_platform::TestPlatform;
use crate::index::{Key, excludes};

const DEADLINE: u64 = u64::MAX;

#[derive(Debug, Clone, Copy)]
enum Shape {
    /// In a single-key window, `stage_first` reads the key's base bucket.
    Lone,
    /// For the first key of a window of two, `prime` reads the bucket.
    First,
    /// For the second key, position 0's `advance` reads the bucket.
    Second,
}

const SHAPES: [Shape; 3] = [Shape::Lone, Shape::First, Shape::Second];

fn filler() -> Key {
    key(0xF7)
}

fn chained(slots: usize) -> Storage<TestPlatform> {
    let mut storage = ready(slots);
    install_seam(&mut storage, one_chain);
    storage
}

type Found = Result<(AllocationId, Key), LookupError>;

#[derive(Debug, PartialEq)]
struct Ends {
    /// The slot named by the base bucket's lowest pair matching the tag
    /// before `between` runs.
    named: Option<usize>,
    prepared: Found,
    unrouted: Found,
}

fn ends(storage: &Storage<TestPlatform>, asked: Key, shape: Shape, between: impl FnOnce()) -> Ends {
    let mut preparation = Preparation::new(storage);
    let (context, hinted): (PreparedLookup<'_, TestPlatform>, _) = logged(|| match shape {
        Shape::Lone => {
            preparation.derive_ahead(&[asked], 0);
            preparation.hint_head();
            preparation.stage_first();
            preparation.take(0, &asked)
        }
        Shape::First => {
            preparation.prime(&[asked, filler()], 0);
            preparation.take(0, &asked)
        }
        Shape::Second => {
            let keys = [filler(), asked];
            preparation.prime(&keys, 0);
            let _ = preparation.take(0, &keys[0]);
            preparation.advance(&keys, 0);
            preparation.take(1, &asked)
        }
    });
    assert!(
        context.route().is_some(),
        "premise: the lookahead routed the asked key"
    );
    let tag = storage.route(&asked).unwrap().tag();
    let named = search_start(storage, &asked).0.peek_slot(tag);
    match named {
        Some(slot) => assert!(
            hinted.ends_with(&slot_lines(storage, slot)),
            "premise: the lookahead's last hints are the named slot's lines, {shape:?}"
        ),
        None => {
            let search: Vec<_> = [asked, filler()]
                .iter()
                .flat_map(|key| {
                    let [first, second] = bucket_lines(storage, key);
                    [summary_line(storage, key), first, second]
                })
                .collect();
            assert!(
                hinted.contains(&summary_line(storage, &asked)),
                "the lookahead asks for the asked key's summary line, {shape:?}: {hinted:?}"
            );
            assert!(
                hinted.iter().all(|hint| search.contains(hint)),
                "a bucket that names no slot leaves the lookahead's hints at its keys' summary \
                 and bucket lines, {shape:?}: {hinted:?}"
            );
        }
    }
    between();
    let mut reader = storage.register().unwrap();
    let prepared = reader
        .lookup_prepared(&context, RETRIES, &mut budget())
        .map(|lease| (lease.id(), *lease.key()));
    let unrouted = lookup(&mut reader, &asked, RETRIES).map(|lease| (lease.id(), *lease.key()));
    Ends {
        named,
        prepared,
        unrouted,
    }
}

#[test]
fn a_key_published_after_the_bucket_read_hits_its_new_object() {
    for shape in SHAPES {
        for admitted in [false, true] {
            let storage = chained(8);
            let asked = key(0x21);
            if admitted {
                let twin = key(0x22);
                let id = publish(&storage, twin, DEADLINE, &body(0x22));
                remove(&storage, &twin, id);
            }
            let summary = search_start(&storage, &asked).1.load(Ordering::Relaxed);
            let tag = storage.route(&asked).unwrap().tag();
            assert_eq!(
                !excludes(summary, tag),
                admitted,
                "premise: the summary the lookahead reads, {shape:?}"
            );
            let mut published = None;
            let found = ends(&storage, asked, shape, || {
                published = Some(publish(&storage, asked, DEADLINE, &body(0x21)));
            });
            let id = published.unwrap();
            assert_eq!(
                found,
                Ends {
                    named: None,
                    prepared: Ok((id, asked)),
                    unrouted: Ok((id, asked)),
                },
                "{shape:?}, admitted {admitted}"
            );
            assert_eq!(reserved(&storage), 0, "{shape:?}, admitted {admitted}");
        }
    }
}

#[test]
fn a_published_key_hits_its_own_object() {
    for shape in SHAPES {
        let storage = chained(8);
        let asked = key(0x21);
        let id = publish(&storage, asked, DEADLINE, &body(0x21));
        let found = ends(&storage, asked, shape, || {});
        assert_eq!(
            found,
            Ends {
                named: Some(id.slot_index()),
                prepared: Ok((id, asked)),
                unrouted: Ok((id, asked)),
            },
            "{shape:?}"
        );
        assert_eq!(reserved(&storage), 0, "{shape:?}");
    }
}

#[test]
fn an_absent_key_is_missing() {
    for shape in SHAPES {
        let storage = chained(8);
        publish(&storage, key(0x21), DEADLINE, &body(0x21));
        let found = ends(&storage, key(0x31), shape, || {});
        assert_eq!(
            found,
            Ends {
                named: None,
                prepared: Err(LookupError::Missing),
                unrouted: Err(LookupError::Missing),
            },
            "{shape:?}"
        );
    }
}

#[test]
fn a_key_removed_after_the_bucket_read_is_missing() {
    for shape in SHAPES {
        let storage = chained(8);
        let asked = key(0x21);
        let id = publish(&storage, asked, DEADLINE, &body(0x21));
        let found = ends(&storage, asked, shape, || remove(&storage, &asked, id));
        assert_eq!(
            found,
            Ends {
                named: Some(id.slot_index()),
                prepared: Err(LookupError::Missing),
                unrouted: Err(LookupError::Missing),
            },
            "{shape:?}"
        );
        assert_eq!(reserved(&storage), 0, "{shape:?}");
    }
}

/// After reuse, the slot named by the bucket holds the successor's object
/// under a different key.
#[test]
fn a_key_whose_slot_was_reused_after_the_bucket_read_is_missing() {
    for shape in SHAPES {
        let storage = chained(2);
        let asked = key(0x21);
        publish(&storage, key(0x11), DEADLINE, &body(0x11));
        let old = publish(&storage, asked, DEADLINE, &body(0x21));
        let mut successor = None;
        let found = ends(&storage, asked, shape, || {
            invalidate(&storage, &asked).expect("premise: the invalidation is recorded");
            drain(&storage);
            successor = Some(publish(&storage, key(0x31), DEADLINE, &body(0x31)));
        });
        let successor = successor.unwrap();
        assert_eq!(
            successor.slot_index(),
            old.slot_index(),
            "premise: the successor reuses the slot, {shape:?}"
        );
        assert_ne!(successor, old, "premise: a new incarnation, {shape:?}");
        assert_eq!(
            found,
            Ends {
                named: Some(old.slot_index()),
                prepared: Err(LookupError::Missing),
                unrouted: Err(LookupError::Missing),
            },
            "{shape:?}"
        );
        assert_eq!(refs(&storage, successor), 1, "{shape:?}");
        assert_eq!(reserved(&storage), 0, "{shape:?}");
    }
}

/// Both keys match the same tag, so each bucket read names the slot in the
/// lower pair.
#[test]
fn two_keys_of_one_tag_in_one_bucket_each_hit_their_own_object() {
    for shape in SHAPES {
        let storage = chained(8);
        let (first, second) = (key(0x21), key(0x22));
        let lower = publish(&storage, first, DEADLINE, &body(0x21));
        let upper = publish(&storage, second, DEADLINE, &body(0x22));
        assert_ne!(lower.slot_index(), upper.slot_index(), "{shape:?}");
        for (asked, id) in [(first, lower), (second, upper)] {
            let found = ends(&storage, asked, shape, || {});
            assert_eq!(
                found,
                Ends {
                    named: Some(lower.slot_index()),
                    prepared: Ok((id, asked)),
                    unrouted: Ok((id, asked)),
                },
                "{shape:?}"
            );
        }
        assert_eq!(reserved(&storage), 0, "{shape:?}");
    }
}
