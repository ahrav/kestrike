//! Each test drives one replay window, `session::accept` over a bitmap of `Sessions::words(window_cap)`
//! words, beside a set model written apart from the code. The model keeps the highest sequence accepted and
//! the set of every sequence accepted, and decides by the window's rule: sequence 0 and a sequence at or below `highest`
//! minus the bitmap's entry count are `Stale`, a sequence the set holds is `Duplicate`, anything else is
//! accepted. Every verdict of the window must equal the model's, and a refused call must leave the bitmap
//! and the highest sequence as they were.

use std::collections::BTreeSet;

use super::session::{Newest, SessionReject, Sessions, accept};

/// How a sequence met the window, by the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Arrival {
    /// Above every sequence accepted before.
    InOrder,
    /// Below the highest sequence, inside the window, not seen before.
    Late,
    /// Seen before, when it arrived in order.
    AgainAfterInOrder,
    /// Seen before, when it arrived late.
    AgainAfterLate,
    /// Sequence 0.
    Zero,
    /// At or below the highest sequence minus the entry count.
    BelowWindow,
}

/// The set model of one replay window of `entries` entries.
struct Model {
    entries: u64,
    highest: u64,
    seen: BTreeSet<u64>,
    late: BTreeSet<u64>,
}

impl Model {
    fn new(entries: u64) -> Self {
        Self {
            entries,
            highest: 0,
            seen: BTreeSet::new(),
            late: BTreeSet::new(),
        }
    }

    #[unit_fixture]
    /// Decides `sequence` and records it when it is accepted.
    fn arrive(&mut self, sequence: u64) -> Arrival {
        if sequence == 0 {
            return Arrival::Zero;
        }
        if sequence > self.highest {
            self.highest = sequence;
            self.seen.insert(sequence);
            return Arrival::InOrder;
        }
        if self.highest - sequence >= self.entries {
            return Arrival::BelowWindow;
        }
        if self.seen.contains(&sequence) {
            return if self.late.contains(&sequence) {
                Arrival::AgainAfterLate
            } else {
                Arrival::AgainAfterInOrder
            };
        }
        self.seen.insert(sequence);
        self.late.insert(sequence);
        Arrival::Late
    }
}

#[unit_fixture]
/// The verdict the window's rule gives an arrival.
fn verdict_of(arrival: Arrival) -> Result<(), SessionReject> {
    match arrival {
        Arrival::InOrder | Arrival::Late => Ok(()),
        Arrival::AgainAfterInOrder | Arrival::AgainAfterLate => Err(SessionReject::Duplicate),
        Arrival::Zero | Arrival::BelowWindow => Err(SessionReject::Stale),
    }
}

/// One replay window as the receiver keeps it, beside its model.
struct Window {
    bits: Vec<u64>,
    newest: Newest,
    model: Model,
    /// Each kind of arrival the history reached.
    reached: BTreeSet<Arrival>,
}

/// One call whose result differs from the model's, or that changed state it must not.
#[derive(Debug, PartialEq, Eq)]
struct Difference {
    step: usize,
    sequence: u64,
    arrival: Arrival,
    got: Result<(), SessionReject>,
    /// Whether a refused call left the bitmap and the newest sequence unchanged.
    refusal_kept_state: bool,
    /// Whether the window's highest sequence equals the model's after the call.
    highest_agrees: bool,
}

impl Window {
    fn new(window_cap: u32) -> Self {
        let words = Sessions::words(window_cap);
        Self {
            bits: vec![0; words],
            newest: Newest::default(),
            model: Model::new(words as u64 * 64),
            reached: BTreeSet::new(),
        }
    }

    #[unit_fixture]
    /// Offers `sequence` to the window and the model and returns how they differ, if they do.
    fn offer(&mut self, step: usize, sequence: u64) -> Option<Difference> {
        let before = (self.bits.clone(), self.newest);
        let arrival = self.model.arrive(sequence);
        let got = accept(&mut self.bits, &mut self.newest, sequence);
        self.reached.insert(arrival);
        let refusal_kept_state = got.is_ok() || (self.bits.clone(), self.newest) == before;
        let highest_agrees = self.newest.sequence == self.model.highest;
        (got != verdict_of(arrival) || !refusal_kept_state || !highest_agrees).then_some(
            Difference {
                step,
                sequence,
                arrival,
                got,
                refusal_kept_state,
                highest_agrees,
            },
        )
    }

    #[unit_fixture]
    /// Offers each sequence in turn and returns every difference.
    fn offer_all(&mut self, sequences: impl IntoIterator<Item = u64>) -> Vec<Difference> {
        let mut differences = Vec::new();
        for (step, sequence) in sequences.into_iter().enumerate() {
            differences.extend(self.offer(step, sequence));
        }
        differences
    }
}

const EVERY_ARRIVAL: [Arrival; 6] = [
    Arrival::InOrder,
    Arrival::Late,
    Arrival::AgainAfterInOrder,
    Arrival::AgainAfterLate,
    Arrival::Zero,
    Arrival::BelowWindow,
];

/// A window of `window_cap = 100` has `(100 + 64)` entries rounded up to whole words: 3 words, 192 entries.
/// The history arrives in order, leaves sequence 6 out and delivers it late, replays a late and an in-order
/// sequence, then moves the window to 300 and probes its lower bound, 300 - 192 = 108, from both sides.
#[test]
fn a_late_arrival_is_recorded_and_its_replay_is_a_duplicate() {
    assert_eq!(
        Sessions::words(100),
        3,
        "premise: 164 entries round up to three words"
    );
    let mut window = Window::new(100);
    let history = [
        1, 2, 3, 4, 5, // in order
        7, 8, 9, 10,  // 6 is left out
        6,   // late, inside the window: accepted
        6,   // the late arrival again: duplicate
        6,   // and again
        7,   // an in-order arrival again: duplicate
        0,   // stale
        300, // the window moves: its entries are 109..=300
        108, // at the bound: stale
        107, // below the bound: stale
        1, 6, 10,  // aged out, seen or not: stale
        109, // the lowest entry, late: accepted
        109, // again: duplicate
        299, 236, 237, 172, // late in each word of the window: accepted
        299, 236, 237, 172, // each again: duplicate
        300, // the newest again: duplicate
        301, 365, // in order, the second into the next word
        299, 236, 237, // seen late before the window moved, still inside it: duplicate
        172, 173, // 365 - 192 = 173 is the bound: both stale
        174, // the lowest entry, late: accepted
        174, // again: duplicate
        0,
    ];
    let differences = window.offer_all(history);
    let reached: Vec<Arrival> = window.reached.iter().copied().collect();
    assert_eq!(differences, [], "the window differs from the set model");
    assert_eq!(
        reached, EVERY_ARRIVAL,
        "premise: the history reaches every kind of arrival"
    );
}

/// A fixed pseudo-random history over windows of several sizes: from each state the next sequence is drawn
/// in order (by a small step or a jump past the window), late inside the window, from the sequences seen
/// before, at the window's lower bound, below it, or as 0. The window and the model agree on every call.
#[test]
fn every_verdict_over_a_fixed_reordered_history_equals_the_set_model() {
    for (window_cap, words) in [
        (0u32, 1usize),
        (1, 2),
        (63, 2),
        (64, 2),
        (100, 3),
        (1000, 17),
    ] {
        assert_eq!(
            Sessions::words(window_cap),
            words,
            "premise: window_cap + 64 entries in whole words"
        );
        let mut window = Window::new(window_cap);
        let entries = words as u64 * 64;
        // A 64-bit linear congruential generator with fixed constants and seed; the high bits are used.
        let mut state = 0x2545_f491_4f6c_dd1d_u64 ^ u64::from(window_cap);
        let mut draw = |below: u64| {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 33) % below
        };
        let mut seen: Vec<u64> = Vec::new();
        let mut differences = Vec::new();
        for step in 0..20_000 {
            let highest = window.model.highest;
            let sequence = match draw(16) {
                0..=3 => highest + 1 + draw(3),
                4 => highest + entries / 2 + draw(entries),
                5 => highest + entries + draw(3 * entries),
                6..=9 => highest.saturating_sub(draw(entries)),
                10..=12 if !seen.is_empty() => {
                    seen[seen.len() - 1 - draw(seen.len().min(48) as u64) as usize]
                }
                13 => highest.saturating_sub(entries),
                14 => highest.saturating_sub(entries + 1 + draw(entries)),
                _ => draw(2) * (highest + 1),
            };
            let difference = window.offer(step, sequence);
            if difference.is_none()
                && window.model.seen.contains(&sequence)
                && seen.last() != Some(&sequence)
            {
                seen.push(sequence);
            }
            differences.extend(difference);
        }
        let reached: Vec<Arrival> = window.reached.iter().copied().collect();
        assert_eq!(
            differences.first(),
            None,
            "window_cap {window_cap}: the window differs from the set model"
        );
        assert_eq!(
            reached, EVERY_ARRIVAL,
            "premise: window_cap {window_cap}: the history reaches every kind of arrival"
        );
    }
}
