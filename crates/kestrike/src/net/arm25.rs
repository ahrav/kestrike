//! These switches control far cache hints for polls that process multiple read terminals.
//!
//! They act on top of `H24_PROTO=1`, which requests 64 lines at each terminal and folds in steps of 4,096 bytes.
//! With `H25_TERM=0` every terminal requests its burst, with 1 only the first terminal of a poll, with 2 none.
//! With `H25_FIRST=N`, the poll requests the first N lines of the first buffer in verification order after processing its read terminals.
//! With `H25_EARLY=1`, the serve pass submits the waiting reads before it verifies.
//! With `H25_DIST=N`, a verification step requests the lines N lines beyond its own, and with `H25_GRAIN=N` a step folds N lines.
//! With `H25_PEEK=1`, a verification requests the first burst of the next arrived buffer in verification order when it starts, and with 2 the first two bursts.
//! With `H25_STREAM=1`, the look-ahead of a verification step continues into the next arrived buffer.
//! With `H25_CLAMP=1`, a hint stops at the last byte the verification folds.

use std::cell::Cell;

const LINE: usize = 64;
const BURST: usize = 4096;

pub(crate) struct Config {
    pub(crate) term: u8,
    pub(crate) first: usize,
    pub(crate) early: bool,
    pub(crate) dist: usize,
    pub(crate) grain: usize,
    pub(crate) peek: u8,
    pub(crate) stream: bool,
    pub(crate) clamp: bool,
    pub(crate) next: bool,
}

static CONFIG: std::sync::OnceLock<Config> = std::sync::OnceLock::new();

fn number(name: &str) -> u8 {
    std::env::var(name)
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0)
}

#[inline]
pub(crate) fn config() -> &'static Config {
    CONFIG.get_or_init(|| {
        let (peek, stream) = (number("H25_PEEK"), number("H25_STREAM") == 1);
        Config {
            term: number("H25_TERM"),
            first: usize::from(number("H25_FIRST")),
            early: number("H25_EARLY") == 1,
            dist: match number("H25_DIST") { 0 => 2 * BURST, lines => usize::from(lines) * LINE },
            grain: match number("H25_GRAIN") { 0 => BURST, lines => usize::from(lines) * LINE },
            peek,
            stream,
            clamp: number("H25_CLAMP") == 1,
            next: peek != 0 || stream,
        }
    })
}

thread_local! {
    static POLL_FROM: Cell<u64> = const { Cell::new(0) };
    pub(crate) static POLL_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static POLLS: Cell<u64> = const { Cell::new(0) };
    static POLL_TERMS: Cell<usize> = const { Cell::new(0) };
    pub(crate) static HIST: Cell<[u64; 9]> = const { Cell::new([0; 9]) };
    pub(crate) static HINTS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static BURSTS: Cell<u64> = const { Cell::new(0) };
    static NEXT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    static ASKED: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
    static LIMIT: Cell<(usize, usize)> = const { Cell::new((0, 0)) };
}

pub(crate) fn reset() {
    POLL_TICKS.set(0);
    POLLS.set(0);
    HIST.set([0; 9]);
    HINTS.set(0);
    BURSTS.set(0);
}

#[inline]
pub(crate) fn poll_start() {
    super::arm24::turn_start();
    POLL_TERMS.set(0);
    POLL_FROM.set(super::arm8::ticks());
}

#[inline]
pub(crate) fn poll_end() {
    POLL_TICKS.set(POLL_TICKS.get() + (super::arm8::ticks() - POLL_FROM.get()));
    POLLS.set(POLLS.get() + 1);
    let mut hist = HIST.get();
    hist[POLL_TERMS.get().min(8)] += 1;
    HIST.set(hist);
}

/// Requests the lines of the `len` bytes at `base` that `range` covers for the second-level cache.
#[inline]
pub(crate) fn far(base: usize, len: usize, range: std::ops::Range<usize>) {
    let end = range.end.min(len);
    let mut at = range.start - range.start % LINE;
    if at >= end {
        return;
    }
    let mut count = 0;
    while at < end {
        // SAFETY: `prfm` is a hint with no architectural memory effect and cannot fault.
        unsafe {
            core::arch::asm!("prfm pldl2keep, [{0}]", in(reg) base + at, options(nostack, preserves_flags, readonly));
        }
        at += LINE;
        count += 1;
    }
    HINTS.set(HINTS.get() + count);
    BURSTS.set(BURSTS.get() + 1);
}

/// Counts one applied read terminal and returns whether it requests its buffer's first burst.
#[inline]
pub(crate) fn at_terminal() -> bool {
    let nth = POLL_TERMS.get();
    POLL_TERMS.set(nth + 1);
    match config().term {
        0 => true,
        1 => nth == 0,
        _ => false,
    }
}

#[inline]
pub(crate) fn set_next(next: Option<(usize, usize)>) {
    NEXT.set(next.unwrap_or((0, 0)));
}

#[inline]
pub(crate) fn set_limit(bytes: &[u8], limit: usize) {
    LIMIT.set((bytes.as_ptr().addr(), limit.min(bytes.len())));
}

#[inline]
fn limit_of(bytes: &[u8]) -> usize {
    let (base, limit) = LIMIT.get();
    if config().clamp && base == bytes.as_ptr().addr() {
        limit
    } else {
        bytes.len()
    }
}

#[inline]
pub(crate) fn verify_start() {
    let peek = config().peek;
    let (next, len) = NEXT.get();
    if peek == 0 || next == 0 || ASKED.get().0 == next {
        return;
    }
    let upto = BURST * usize::from(peek);
    far(next, len, 0..upto);
    ASKED.set((next, upto.min(len)));
}

#[inline]
pub(crate) fn step(bytes: &[u8], at: usize, to: usize) {
    let base = bytes.as_ptr().addr();
    let limit = limit_of(bytes);
    let dist = config().dist;
    let (asked, upto) = ASKED.get();
    let ahead = if asked == base { upto } else { 0 };
    if at == 0 && ahead < dist {
        far(base, limit, BURST.max(ahead)..dist);
    }
    far(base, limit, at + dist..to + dist);
    if config().stream && to + dist > limit {
        let (next, len) = NEXT.get();
        if next != 0 {
            let from = (at + dist).max(limit) - limit;
            let upto = to + dist - limit;
            far(next, len, from..upto);
            ASKED.set((next, upto.min(len)));
        }
    }
}

pub(crate) fn report(pass: u64) {
    println!(
        "ARM25 pass={pass} polls={} poll_ticks={} hints={} bursts={} hist={:?}",
        POLLS.get(),
        POLL_TICKS.get(),
        HINTS.get(),
        BURSTS.get(),
        HIST.get(),
    );
}

/// Requests the head of the first buffer in verification order.
#[inline]
pub(crate) fn first_burst(base: usize, len: usize) {
    let upto = config().first * LINE;
    far(base, len, 0..upto);
    ASKED.set((base, upto.min(len)));
}

#[inline]
pub(crate) fn grain() -> usize {
    config().grain
}
