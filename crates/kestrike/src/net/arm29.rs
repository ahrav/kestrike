//! Research arm of bet 29 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! Each end's polls by their place behind a GET's admission. The harness calls an end's poll through one
//! function a place, so a sampled call chain names the place its poll held, and books each timed poll's
//! ticks to its place. `SWITCHES` holds the bet's forms of the poll's stages, one bit a form.

use std::cell::Cell;

/// Places an end's polls are booked to: the first seven polls behind an admission, and every later one.
pub(crate) const PLACES: usize = 8;
const FIELDS: usize = 3;

thread_local! {
    /// Polls of each end (0 the owner, 1 the client) since the last admission.
    static PLACE: [Cell<usize>; 2] = const { [const { Cell::new(0) }; 2] };
    /// For each end and place: ticks, polls and busy polls.
    static SUMS: [Cell<u64>; 2 * PLACES * FIELDS] = const { [const { Cell::new(0) }; 2 * PLACES * FIELDS] };
    /// The forms of the poll's stages that are on, one bit each; read from `PAIRPROF_FORMS29`.
    pub(crate) static SWITCHES: Cell<u64> = const { Cell::new(0) };
}

/// Whether form `bit` is on.
#[inline(always)]
pub(crate) fn on(bit: u32) -> bool {
    SWITCHES.get() & (1 << bit) != 0
}

/// Reads `PAIRPROF_FORMS29`, a word of switches.
pub(crate) fn from_env() {
    let word = std::env::var("PAIRPROF_FORMS29")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    SWITCHES.set(word);
    println!("PAIRPROF29 forms={word}");
    oracle_from_env();
}

/// Marks an admission: the polls behind it take the places from the first.
pub(crate) fn admitted() {
    PLACE.with(|place| place.iter().for_each(|count| count.set(0)));
}

/// The place `end`'s next poll takes.
#[inline]
pub(crate) fn place(end: usize) -> usize {
    PLACE.with(|place| place[end].get().min(PLACES - 1))
}

/// Books one timed poll of `end` to its place and moves the end to the next place.
#[inline]
pub(crate) fn book(end: usize, busy: bool, ticks: u64) {
    let at = (end * PLACES + place(end)) * FIELDS;
    SUMS.with(|sums| {
        sums[at].set(sums[at].get() + ticks);
        sums[at + 1].set(sums[at + 1].get() + 1);
        sums[at + 2].set(sums[at + 2].get() + u64::from(busy));
    });
    PLACE.with(|place| place[end].set(place[end].get() + 1));
}

/// Zeroes the sums, at a pass's start.
pub(crate) fn reset() {
    SUMS.with(|sums| sums.iter().for_each(|sum| sum.set(0)));
    admitted();
}

/// One line an end and place that held a poll.
pub(crate) fn report(arm: &str, pass: u64) {
    SUMS.with(|sums| {
        for end in 0..2 {
            for place in 0..PLACES {
                let at = (end * PLACES + place) * FIELDS;
                let (ticks, polls, busy) = (sums[at].get(), sums[at + 1].get(), sums[at + 2].get());
                if polls != 0 {
                    println!(
                        "PAIRPROF29 arm={arm} pass={pass} end={end} place={place} polls={polls} busy={busy} ticks={ticks} ns_per_poll={:.1}",
                        ticks as f64 / polls as f64
                    );
                }
            }
        }
    });
}

thread_local! {
    /// For each place of the owner's polls, the stages its poll leaves out; read from `PAIRPROF_ORACLE29`.
    static ORACLE: [Cell<u32>; PLACES] = const { [const { Cell::new(0) }; PLACES] };
    /// Whether any place leaves a stage out.
    static ORACLE_ON: Cell<bool> = const { Cell::new(false) };
}

/// Reads `PAIRPROF_ORACLE29`: one hexadecimal word a place, colon separated; a place with no word leaves
/// nothing out.
pub(crate) fn oracle_from_env() {
    let text = std::env::var("PAIRPROF_ORACLE29").unwrap_or_default();
    let mut any = false;
    ORACLE.with(|oracle| {
        for (place, word) in text.split(':').filter(|word| !word.is_empty()).enumerate().take(PLACES) {
            let mask = u32::from_str_radix(word, 16).expect("a hexadecimal word of stages");
            oracle[place].set(mask);
            any |= mask != 0;
        }
    });
    ORACLE_ON.set(any);
    println!("PAIRPROF29 oracle={text}");
}

/// The stages the owner's next poll leaves out.
#[inline(always)]
pub(crate) fn mask() -> u32 {
    if ORACLE_ON.get() {
        ORACLE.with(|oracle| oracle[place(0)].get())
    } else {
        0
    }
}
