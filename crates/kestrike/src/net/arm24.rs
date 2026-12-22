//! Research arm of bet 24 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! `H24_COLD=1` leaves each read buffer out of the caches behind the simulated disk's copy.
//! `H24_T`, `H24_B`, `H24_C` and `H24_V` are `LEVEL:FROM:COUNT`: hints for lines `FROM..FROM + COUNT` of each read buffer that arrived in this turn, at the terminal, behind the receive, ahead of the storage's prepared poll and at a buffer's first verification step. Level 9 at the terminal is the tree's two first-level lines.
//! `H24_SPIN=TICKS` waits that many counter ticks ahead of the prepared poll; the wait is summed apart.

use std::cell::Cell;

const LINE: usize = 64;
const SIDE_LEN: usize = 1 << 16;

#[derive(Clone, Copy)]
pub(crate) struct Place {
    pub(crate) level: u8,
    pub(crate) from: usize,
    pub(crate) count: usize,
}

pub(crate) struct Config {
    pub(crate) cold: bool,
    pub(crate) terminal: Place,
    pub(crate) behind_receive: Place,
    pub(crate) ahead_prepared: Place,
    pub(crate) at_verify: Place,
    pub(crate) spin: u64,
    pub(crate) timed: bool,
    pub(crate) in_pass: Place,
    pub(crate) in_pass_from: usize,
    pub(crate) dio: u8,
    pub(crate) proto: u8,
    pub(crate) phantom: usize,
}

static CONFIG: std::sync::OnceLock<Config> = std::sync::OnceLock::new();

fn place(name: &str, default: Place) -> Place {
    let Ok(text) = std::env::var(name) else {
        return default;
    };
    let parts: Vec<usize> = text
        .split(':')
        .map(|part| part.parse().expect("a number"))
        .collect();
    Place {
        level: parts[0] as u8,
        from: parts[1],
        count: parts[2],
    }
}

#[inline]
pub(crate) fn config() -> &'static Config {
    CONFIG.get_or_init(|| {
        let none = Place {
            level: 0,
            from: 0,
            count: 0,
        };
        Config {
            cold: std::env::var("H24_COLD").is_ok_and(|value| value == "1"),
            timed: std::env::var("H24_TIMED").is_ok_and(|value| value == "1"),
            in_pass: place("H24_F", none),
            in_pass_from: std::env::var("H24_FU").ok().and_then(|text| text.parse().ok()).unwrap_or(0),
            dio: std::env::var("H24_DIO_MODE").ok().and_then(|text| text.parse().ok()).unwrap_or(0),
            proto: std::env::var("H24_PROTO").ok().and_then(|text| text.parse().ok()).unwrap_or(0),
            phantom: std::env::var("H24_PHANTOM").ok().and_then(|text| text.parse().ok()).unwrap_or(0),
            terminal: place(
                "H24_T",
                Place {
                    level: 9,
                    from: 0,
                    count: 2,
                },
            ),
            behind_receive: place("H24_B", none),
            ahead_prepared: place("H24_C", none),
            at_verify: place("H24_V", none),
            spin: std::env::var("H24_SPIN")
                .ok()
                .and_then(|text| text.parse().ok())
                .unwrap_or(0),
        }
    })
}

thread_local! {
    static ARRIVED: Cell<[(usize, usize); 8]> = const { Cell::new([(0, 0); 8]) };
    static ARRIVED_N: Cell<usize> = const { Cell::new(0) };
    pub(crate) static FLUSHED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static FLUSH_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static HINTS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TERMINALS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static MOST: Cell<u64> = const { Cell::new(0) };
    pub(crate) static SPIN_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static VERIFY_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static GAP_TICKS: Cell<u64> = const { Cell::new(0) };
    static TERMINAL_AT: Cell<u64> = const { Cell::new(0) };
    static HINTED: Cell<usize> = const { Cell::new(0) };
    static UPTO: Cell<usize> = const { Cell::new(0) };
    static ARENA: Cell<usize> = const { Cell::new(0) };
    static CURSOR: Cell<usize> = const { Cell::new(0) };
    pub(crate) static PHANTOMS: Cell<u64> = const { Cell::new(0) };
    static DIO: std::cell::RefCell<Option<Dio>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn reset() {
    for sum in [
        &FLUSHED,
        &FLUSH_TICKS,
        &HINTS,
        &TERMINALS,
        &MOST,
        &SPIN_TICKS,
        &VERIFY_TICKS,
        &GAP_TICKS,
    ] {
        sum.set(0);
    }
}

/// The simulated disk copied a read's bytes into `host`.
#[inline(never)]
pub(crate) fn device_wrote(host: &mut [u8], start: usize) {
    if config().dio != 0 {
        return dio_read(host, start);
    }
    if !config().cold {
        return;
    }
    let from = super::arm8::ticks();
    let (mut at, end) = (host.as_ptr().addr() & !(LINE - 1), host.as_ptr().addr() + host.len());
    while at < end {
        // SAFETY: `at` lies in the buffer the disk just wrote; the instruction changes no byte of it.
        unsafe { core::arch::asm!("dc civac, {0}", in(reg) at, options(nostack, preserves_flags)) };
        at += LINE;
    }
    // SAFETY: a barrier.
    unsafe { core::arch::asm!("dsb ish", options(nostack, preserves_flags)) };
    FLUSH_TICKS.set(FLUSH_TICKS.get() + (super::arm8::ticks() - from));
    FLUSHED.set(FLUSHED.get() + 1);
}

#[inline(always)]
fn hint(level: u8, at: usize) {
    // SAFETY: a hint reads and writes nothing and cannot fault.
    unsafe {
        if level == 2 {
            core::arch::asm!("prfm pldl2keep, [{0}]", in(reg) at, options(nostack, preserves_flags, readonly));
        } else {
            core::arch::asm!("prfm pldl1keep, [{0}]", in(reg) at, options(nostack, preserves_flags, readonly));
        }
    }
}

#[inline]
fn lines(place: Place, start: usize, len: usize) {
    if place.level == 0 || place.count == 0 {
        return;
    }
    let last = len.div_ceil(LINE);
    let to = (place.from + place.count).min(last);
    let mut line = place.from;
    while line < to {
        hint(place.level, start + line * LINE);
        line += 1;
    }
    if to > place.from {
        HINTS.set(HINTS.get() + (to - place.from) as u64);
    }
}

/// The owner's turn starts.
#[inline]
pub(crate) fn turn_start() {
    ARRIVED_N.set(0);
    HINTED.set(0);
}

/// A read's terminal was applied; returns whether the tree's own hints are wanted.
#[inline]
pub(crate) fn terminal(bytes: &[u8]) -> bool {
    let config = config();
    let n = ARRIVED_N.get();
    if n < 8 {
        let mut arrived = ARRIVED.get();
        arrived[n] = (bytes.as_ptr().addr(), bytes.len());
        ARRIVED.set(arrived);
        ARRIVED_N.set(n + 1);
    }
    TERMINALS.set(TERMINALS.get() + 1);
    MOST.set(MOST.get().max(n as u64 + 1));
    if n == 0 && config.timed {
        TERMINAL_AT.set(super::arm8::ticks());
    }
    if config.terminal.level == 9 {
        return true;
    }
    lines(config.terminal, bytes.as_ptr().addr(), bytes.len());
    false
}

#[inline]
fn each(place: Place) {
    if place.level == 0 {
        return;
    }
    let arrived = ARRIVED.get();
    for &(start, len) in &arrived[..ARRIVED_N.get()] {
        lines(place, start, len);
    }
}

#[inline]
pub(crate) fn behind_receive() {
    each(config().behind_receive);
}

#[inline]
pub(crate) fn ahead_prepared() {
    let config = config();
    each(config.ahead_prepared);
    if config.timed && ARRIVED_N.get() != 0 {
        GAP_TICKS.set(GAP_TICKS.get() + (super::arm8::ticks() - TERMINAL_AT.get()));
    }
    if config.spin != 0 && ARRIVED_N.get() != 0 {
        let from = super::arm8::ticks();
        while super::arm8::ticks() - from < config.spin {}
        SPIN_TICKS.set(SPIN_TICKS.get() + (super::arm8::ticks() - from));
    }
}

/// A verification step starts on `bytes` with `fed` bytes folded so far.
#[inline]
pub(crate) fn at_verify(bytes: &[u8]) {
    if HINTED.get() == bytes.as_ptr().addr() {
        return;
    }
    HINTED.set(bytes.as_ptr().addr());
    let config = config();
    UPTO.set(config.in_pass_from);
    lines(config.at_verify, bytes.as_ptr().addr(), bytes.len());
}

#[inline]
pub(crate) fn time_start() -> u64 {
    if config().timed && ARRIVED_N.get() != 0 {
        super::arm8::ticks()
    } else {
        0
    }
}

#[inline]
pub(crate) fn time_end(sum: &'static std::thread::LocalKey<Cell<u64>>, from: u64) {
    if from != 0 {
        sum.set(sum.get() + (super::arm8::ticks() - from));
    }
}

pub(crate) fn report(pass: u64) {
    println!(
        "PAIRPROF24 pass={pass} cold={} flushed={} flush_ticks={} terminals={} most={} hints={} spin_ticks={} verify_ticks={} gap_ticks={}",
        config().cold as u8,
        FLUSHED.get(),
        FLUSH_TICKS.get(),
        TERMINALS.get(),
        MOST.get(),
        HINTS.get(),
        SPIN_TICKS.get(),
        VERIFY_TICKS.get(),
        GAP_TICKS.get(),
    );
}

/// A verification step is about to fold bytes up to `end` of `bytes`: `H24_F=LEVEL:AHEAD:STEP` asks for up to `STEP` further lines, as far as `AHEAD` lines beyond `end`, from the line the earlier places reached (`H24_FU`).
#[inline]
pub(crate) fn in_pass(bytes: &[u8], end: usize) {
    let place = config().in_pass;
    if place.level == 0 {
        return;
    }
    let last = bytes.len().div_ceil(LINE);
    let target = (end / LINE + place.from).min(last);
    let upto = UPTO.get();
    if target > upto {
        let to = target.min(upto + place.count);
        let start = bytes.as_ptr().addr();
        let mut line = upto;
        while line < to {
            hint(place.level, start + line * LINE);
            line += 1;
        }
        HINTS.set(HINTS.get() + (to - upto) as u64);
        UPTO.set(to);
    }
}

struct Dio {
    direct: i32,
    cached: i32,
    seen: std::collections::HashSet<(usize, usize)>,
    side: *mut u8,
}

/// Reads the bytes the simulated disk just copied into `host` again from a mirror file on this worker's volume: with `H24_DIO_MODE=1` by direct I/O, so the volume's controller writes them into `host`; with 2 through the page cache.
#[inline(never)]
fn dio_read(host: &mut [u8], start: usize) {
    let from = super::arm8::ticks();
    DIO.with(|dio| {
        let mut dio = dio.borrow_mut();
        let dio = dio.get_or_insert_with(|| {
            let path = std::env::var("H24_DIO").expect("the mirror file");
            let path = std::ffi::CString::new(path).unwrap();
            // SAFETY: `path` is a live C string.
            let cached = unsafe { libc::open(path.as_ptr(), libc::O_RDWR | libc::O_CREAT, 0o600) };
            // SAFETY: as above.
            let direct = unsafe { libc::open(path.as_ptr(), libc::O_RDONLY | libc::O_DIRECT) };
            assert!(cached >= 0 && direct >= 0, "the mirror file opens");
            Dio {
                direct,
                cached,
                seen: std::collections::HashSet::new(),
                // SAFETY: a layout of nonzero size.
                side: unsafe { std::alloc::alloc_zeroed(std::alloc::Layout::from_size_align(SIDE_LEN, 4096).unwrap()) },
            }
        });
        if dio.seen.insert((start, host.len())) {
            // SAFETY: `host` is live for the call.
            let wrote = unsafe { libc::pwrite(dio.cached, host.as_ptr().cast(), host.len(), start as i64) };
            assert_eq!(wrote, host.len() as isize, "the mirror write");
            // SAFETY: a descriptor this thread opened.
            assert_eq!(unsafe { libc::fdatasync(dio.cached) }, 0);
        }
        if config().dio == 3 {
            assert!(host.len() <= SIDE_LEN);
            // SAFETY: `dio.side` holds `SIDE_LEN` writable bytes this thread alone reaches.
            let side = unsafe { std::slice::from_raw_parts_mut(dio.side, host.len()) };
            // SAFETY: `side` is live and writable for the call.
            let read = unsafe { libc::pread(dio.direct, side.as_mut_ptr().cast(), side.len(), start as i64) };
            assert_eq!(read, host.len() as isize, "the side read");
            host.copy_from_slice(side);
            FLUSH_TICKS.set(FLUSH_TICKS.get() + (super::arm8::ticks() - from));
            FLUSHED.set(FLUSHED.get() + 1);
            return;
        }
        let fd = if config().dio == 1 { dio.direct } else { dio.cached };
        // SAFETY: `host` is live and writable for the call.
        let read = unsafe { libc::pread(fd, host.as_mut_ptr().cast(), host.len(), start as i64) };
        assert_eq!(
            read,
            host.len() as isize,
            "the mirror read at {start} of {} bytes to {:p}: {}",
            host.len(),
            host.as_ptr(),
            std::io::Error::last_os_error()
        );
    });
    FLUSH_TICKS.set(FLUSH_TICKS.get() + (super::arm8::ticks() - from));
    FLUSHED.set(FLUSHED.get() + 1);
}

/// `H24_PROTO`: 1 the form of the prototype branch (a burst at the terminal, then the verification folds in steps of 4,096 bytes, each asking for its own image two steps ahead), 2 the same with no split of a fold and one burst of 64 lines a fold, 3 with no split and no cap.
#[inline]
pub(crate) fn proto() -> u8 {
    config().proto
}

/// Asks the second-level cache for the lines of `bytes` that `range` covers, clamped to `bytes`.
#[inline]
pub(crate) fn far(bytes: &[u8], range: std::ops::Range<usize>) {
    let end = range.end.min(bytes.len());
    let mut at = range.start - range.start % LINE;
    let mut count = 0;
    while at < end {
        hint(2, bytes.as_ptr().addr() + at);
        at += LINE;
        count += 1;
    }
    HINTS.set(HINTS.get() + count);
}

const ARENA_LEN: usize = 256 << 20;

/// `H24_PHANTOM=K`: ahead of a terminal's own burst, asks the second-level cache for `K` bursts of 64 lines of memory nothing else reads (a 256 MiB arena taken in turn), which stand for the bursts of `K` other terminals of the same turn.
#[inline]
pub(crate) fn phantom() {
    let bursts = config().phantom;
    if bursts == 0 {
        return;
    }
    let mut arena = ARENA.get();
    if arena == 0 {
        let layout = std::alloc::Layout::from_size_align(ARENA_LEN, 4096).unwrap();
        // SAFETY: a layout of nonzero size.
        let base = unsafe { std::alloc::alloc(layout) };
        assert!(!base.is_null());
        let mut at = 0;
        while at < ARENA_LEN {
            // SAFETY: `at` lies inside the allocation.
            unsafe { base.add(at).write(at as u8) };
            at += 4096;
        }
        arena = base.addr();
        ARENA.set(arena);
    }
    let cursor = CURSOR.get();
    let mut line = 0;
    while line < bursts * 64 {
        hint(2, arena + cursor + line * LINE);
        line += 1;
    }
    CURSOR.set((cursor + bursts * 4096) % (ARENA_LEN - (64 << 10)));
    PHANTOMS.set(PHANTOMS.get() + (bursts * 64) as u64);
}
