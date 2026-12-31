//! Weak-memory kernels that drive the production sequence bracket, the
//! publication anchor, the parked-credit steps and the journal's attachment
//! words (`JournalWords::attachment`, `JournalWords::claim` with its
//! `Publication::publish` against `JournalWords::admits`, and two claims
//! against each other) on real threads. They are
//! sized for a Miri many-seed sweep, and the ordinary suite runs them too.
//!
//! Each kernel races one bounded attempt per participant on shared atomics.
//! A start barrier precedes the contested protocol events and the joins
//! follow them; the contested store and load pairs run unsynchronized
//! between the two. Every field a reader copies optimistically is an
//! atomic, so a copy the sequence later rejects is race-free.
//!
//! Under Miri each seed picks one schedule and one set of weak-memory
//! outcomes. The interpreter bounds store buffers and approximates `SeqCst`
//! accesses, allowing fewer behaviors than C++20 in some cases, so the
//! seeds are samples, and which of them show a weakening moves with the test
//! binary. Removing `Busy::begin`'s `Release` fence goes undetected over all 64
//! seeds and rests on the `sequence` module's argument. With the even store
//! `Relaxed` as well, the sequence kernel fails on 14 seeds and the
//! publication kernel on one. SC-fence weakening evidence belongs to the RC11
//! lanes, and the physical clock sample of the publication bracket lies
//! outside these kernels. Three attach mutations fail
//! `miri_weak_memory_attach_verdict_carries_the_bound_layout` under the
//! sweep's flags: the verdict stored ahead of the layout on 24 of the 64
//! seeds, the verdict stored ahead of the pair on 3, and a relaxed load of
//! the verdict in the layout's reader on 5.
//!
//! The sequence, publication and credit kernels each have a negative control
//! that runs the kernel's own body with one wrong part, which a parameter of
//! the production functions carries, and must panic at the kernel's own
//! assertion. One round shows a weakened ordering on some seeds only, so such
//! a control repeats the kernel under one seed until a round shows it, and
//! runs under Miri alone: a native host need never show it.

macro_rules! unit_test {
    ($($test:tt)*) => { $crate::library_unit_test! { $($test)* } };
}

use std::sync::Barrier;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::thread;

use super::credit::{Sequential, Strength, clear, credits, park, reset};
use super::device::BlockWrite;
use super::extent::ExtentLocator;
use super::recovery::JournalWords;
use super::slot::Record;
use super::word::{self, REF};
use crate::index::{Busy, SeqWord, read_stable, still};
use crate::net::ownership::Shard;

/// The rounds within which a control must show its forbidden outcome.
#[cfg(miri)]
const ROUNDS: usize = 200;

/// A writer moves two fields from 0 to 1 inside the production bracket over
/// `sequence`, which holds 0, while a reader makes one optimistic copy. A
/// copy the reader accepts is checked against the stable value it started from.
fn seqlock_kernel<W: SeqWord + Sync>(sequence: W) {
    let fields = [AtomicU64::new(0), AtomicU64::new(0)];
    let start = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            let busy = Busy::begin(&sequence, 0);
            for field in &fields {
                field.store(1, Ordering::Relaxed);
            }
            busy.commit();
        });
        start.wait();
        if let Ok(stable) = read_stable(&sequence) {
            let copy = fields.each_ref().map(|field| field.load(Ordering::SeqCst));
            if still(&sequence, stable) {
                let expected = if stable == 0 { [0, 0] } else { [1, 1] };
                assert_eq!(
                    copy, expected,
                    "an accepted copy at sequence {stable} is torn"
                );
            }
        }
    });
    assert_eq!(sequence.load(Ordering::Relaxed), 2);
    assert_eq!(
        fields.each_ref().map(|field| field.load(Ordering::Relaxed)),
        [1, 1]
    );
}

/// A copy the reader accepts matches the stable value it started from: (0, 0) at 0, (1, 1) at 2.
#[test]
fn miri_weak_memory_seqlock_accepts_only_coherent_copies() {
    seqlock_kernel(AtomicU64::new(0));
}

/// A sequence whose every access is `Relaxed`, with an empty release fence.
#[cfg(miri)]
struct RelaxedSequence(AtomicU64);

#[cfg(miri)]
impl SeqWord for RelaxedSequence {
    fn load(&self, _: Ordering) -> u64 {
        self.0.load(Ordering::Relaxed)
    }

    fn store(&self, value: u64, _: Ordering) {
        self.0.store(value, Ordering::Relaxed);
    }

    fn fence_release() {}
}

#[cfg(miri)]
#[test]
#[should_panic(expected = "an accepted copy at sequence")]
fn miri_weak_memory_negative_control_a_relaxed_sequence_accepts_a_torn_copy() {
    for _ in 0..ROUNDS {
        seqlock_kernel(RelaxedSequence(AtomicU64::new(0)));
    }
}

const NONE: u64 = 0;
const CANDIDATE: u64 = 7;
const FINGERPRINT: u64 = 0xF1F1;
const LOCATOR: u64 = 0x10C;

/// A publisher initializes a candidate's fingerprint and locator, installs
/// `anchors` references through the production exchange from a zero count,
/// and stores the pair inside the bracket, while a reader makes one copy.
fn publication_kernel(anchors: usize) {
    let sequence = AtomicU64::new(0);
    let pair = AtomicU64::new(NONE);
    let slot_word = AtomicU64::new(1);
    let record = Record::free();
    let start = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            record.set_fingerprint(FINGERPRINT);
            record.set_locator(ExtentLocator::from_bits(LOCATOR));
            assert!(
                word::install(&slot_word, 1, anchors),
                "an idle unindexed slot"
            );
            let stable = read_stable(&sequence).expect("the publisher holds the only bracket");
            let busy = Busy::begin(&sequence, stable);
            pair.store(CANDIDATE, Ordering::Relaxed);
            busy.commit();
        });
        start.wait();
        if let Ok(stable) = read_stable(&sequence) {
            let seen = pair.load(Ordering::SeqCst);
            let current = slot_word.load(Ordering::Acquire);
            let copied = [record.fingerprint(), record.locator().bits()];
            if still(&sequence, stable) && seen == CANDIDATE {
                assert!(
                    word::refs(current) >= 1,
                    "a visible candidate without its anchor"
                );
                assert_eq!(
                    copied,
                    [FINGERPRINT, LOCATOR],
                    "a visible candidate left uninitialized"
                );
            }
        }
    });
    assert_eq!(read_stable(&sequence), Ok(2));
    assert_eq!(pair.load(Ordering::Relaxed), CANDIDATE);
    let anchored = slot_word.load(Ordering::Relaxed);
    assert!(
        word::refs(anchored) >= 1,
        "a visible candidate without its anchor"
    );
    assert_eq!(
        anchored,
        1 + REF,
        "the anchor is the slot word's one reference"
    );
}

/// A reader that accepts the candidate sees a counted anchor and both fields initialized.
#[test]
fn miri_weak_memory_publication_keeps_visible_candidate_initialized() {
    publication_kernel(1);
}

/// The joins make the candidate visible to the kernel's last checks, so an anchor that counts nothing fails on every
/// seed and on a native host.
#[test]
#[should_panic(expected = "a visible candidate without its anchor")]
fn miri_weak_memory_negative_control_an_uncounted_anchor_leaves_a_visible_candidate_without_one() {
    publication_kernel(0);
}

const BIT: u64 = 1;

/// A record holds no credit while its bit is still set, the state a take
/// leaves. One park of a credit at strength `P` races one production
/// `Sequential` scan's clear, reload and conditional reset.
fn credit_kernel<P: Strength>() {
    let pool = AtomicUsize::new(0);
    let map = AtomicU64::new(BIT);
    let start = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            park::<P, _, _>(&pool, &map, BIT, 1);
        });
        start.wait();
        clear::<Sequential, _>(&map, BIT);
        if credits(&pool, Sequential::RELOAD) > 0 {
            reset(&map, BIT);
        }
    });
    assert_eq!(credits(&pool, Ordering::Relaxed), 1);
    assert_eq!(
        map.load(Ordering::Relaxed) & BIT,
        BIT,
        "a record holding a credit is unflagged"
    );
}

/// After the park and the scan, the credit is in the word and the bit is set, so the next scan finds it.
#[test]
fn miri_weak_memory_credit_return_and_scan_keep_credit_visible() {
    credit_kernel::<Sequential>();
}

#[cfg(miri)]
#[test]
#[should_panic(expected = "a record holding a credit is unflagged")]
fn miri_weak_memory_negative_control_a_relaxed_park_leaves_its_credit_unflagged() {
    for _ in 0..ROUNDS {
        credit_kernel::<super::litmus_tests::RelaxedCredit>();
    }
}

const SESSION: u64 = (3 << 32) | 10;

/// When `attachment()` observes `BlockWrite::Sealed`, it must return the attached pair with the verdict.
#[test]
fn miri_weak_memory_attachment_verdict_carries_the_pair() {
    let words = JournalWords::default();
    let pair = (Shard::new(7).expect("a nonzero shard"), SESSION);
    let start = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            let publication = words.claim().expect("the words' first claim");
            publication.publish(pair, None, BlockWrite::Sealed);
        });
        start.wait();
        if let Some(found) = words.attachment() {
            assert_eq!(
                found,
                (BlockWrite::Sealed, Some(pair)),
                "a verdict read ahead of the pair stored before it"
            );
        }
    });
    assert_eq!(words.attachment(), Some((BlockWrite::Sealed, Some(pair))));
}

/// The attach's publication stores the bound layout ahead of the verdict, so a reader that observes the verdict
/// admits the bound layout: it reads every word of it. The writer runs the production publication, the claim of
/// `JournalWords::claim` and its `Publication::publish`, and the reader loads the verdict and then asks for the
/// layout.
#[test]
fn miri_weak_memory_attach_verdict_carries_the_bound_layout() {
    use crate::failover::records::Layout;
    let words = JournalWords::default();
    let pair = (Shard::new(7).expect("a nonzero shard"), SESSION);
    let bound = Layout {
        units: 40,
        slots: 3,
        slot_units: 4,
        entries: 123,
    };
    let start = Barrier::new(2);
    thread::scope(|scope| {
        scope.spawn(|| {
            start.wait();
            let publication = words.claim().expect("the words' first claim");
            publication.publish(pair, Some(bound), BlockWrite::Sealed);
        });
        start.wait();
        if words.verdict_stored_relaxed() {
            assert!(
                words.admits(&bound, bound.units),
                "a verdict read ahead of the layout stored before it"
            );
            assert_eq!(
                words.attachment(),
                Some((BlockWrite::Sealed, Some(pair))),
                "a verdict read ahead of the pair stored before it"
            );
        }
    });
    assert!(words.admits(&bound, bound.units));
    assert_eq!(words.attachment(), Some((BlockWrite::Sealed, Some(pair))));
}

/// Two attaches race for the words' one publication, each with its own pair, layout and verdict. One claim wins.
/// A reader that observes a verdict reads the pair and the layout of the publication that stored that verdict, and
/// none of the other's: the refused claim stores no word.
#[test]
fn miri_weak_memory_one_of_two_racing_publications_binds_every_word() {
    use crate::failover::records::Layout;
    let words = JournalWords::default();
    let shard = Shard::new(7).expect("a nonzero shard");
    let layouts = [(4, 123), (2, 41)].map(|(slot_units, entries)| Layout {
        units: 40,
        slots: 3,
        slot_units,
        entries,
    });
    let bound = [BlockWrite::Atomic, BlockWrite::Sealed];
    let pairs = [(shard, SESSION), (shard, SESSION + 1)];
    // What a reader behind a verdict must read: the pair and the layout of the publication that stored it.
    let whole = |words: &JournalWords| {
        let (write, pair) = words.attachment()?;
        let by = usize::from(write == bound[1]);
        assert_eq!(pair, Some(pairs[by]), "a pair of another publication");
        let admits = layouts.map(|layout| words.admits(&layout, layout.units));
        assert_eq!(
            admits,
            [by == 0, by == 1],
            "a layout of another publication"
        );
        Some(by)
    };
    let start = Barrier::new(3);
    let won = thread::scope(|scope| {
        let publishers = [0, 1].map(|by| {
            let (words, start) = (&words, &start);
            scope.spawn(move || {
                start.wait();
                let claimed = words.claim();
                let won = claimed.is_some();
                if let Some(publication) = claimed {
                    publication.publish(pairs[by], Some(layouts[by]), bound[by]);
                }
                won
            })
        });
        start.wait();
        whole(&words);
        publishers.map(|publisher| publisher.join().expect("a publisher's thread"))
    });
    assert_eq!(
        won.iter().filter(|won| **won).count(),
        1,
        "one claim wins: {won:?}"
    );
    let by = usize::from(won[1]);
    assert_eq!(
        whole(&words),
        Some(by),
        "the words hold the winner's verdict"
    );
}
