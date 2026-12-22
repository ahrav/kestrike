use std::cell::{Cell, RefCell};
use std::sync::OnceLock;

use crate::storage::{MaintainError, Maintained, WorkBudget};

pub(crate) const CALL_FIELDS: usize = 10;

const ENABLE: libc::c_ulong = 0x2400;
const DISABLE: libc::c_ulong = 0x2401;

thread_local! {
    pub(crate) static NS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static CALLS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static WORKING: Cell<u64> = const { Cell::new(0) };
    pub(crate) static STEPS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static INSTRUCTIONS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static DEFERRED: Cell<u64> = const { Cell::new(0) };
    pub(crate) static TAG: Cell<u64> = const { Cell::new(0) };
    pub(crate) static HOLD: Cell<bool> = const { Cell::new(false) };
    static WAITED: Cell<u64> = const { Cell::new(0) };
    static START: Cell<(u64, u64)> = const { Cell::new((0, 0)) };
    static LOG: RefCell<Vec<u64>> = const { RefCell::new(Vec::new()) };
    static FD: Cell<i32> = const { Cell::new(-1) };
    static COUNTED: Cell<u64> = const { Cell::new(0) };
}

static WORK: OnceLock<Option<usize>> = OnceLock::new();
static CAP: OnceLock<u64> = OnceLock::new();

pub(crate) fn number(name: &str) -> Option<u64> {
    std::env::var(name).ok().and_then(|text| text.parse().ok())
}

#[inline]
pub(crate) fn work(configured: usize) -> usize {
    if HOLD.get() {
        return 0;
    }
    WORK.get_or_init(|| number("MAINTWORK64").map(|steps| steps as usize))
        .unwrap_or(configured)
}

#[inline]
pub(crate) fn turn_start(received: u64, sent: u64) {
    START.set((received, sent));
}

#[inline]
pub(crate) fn put_off(received: u64, sent: u64) -> bool {
    let cap = *CAP.get_or_init(|| number("FORM64").unwrap_or(0));
    if cap == 0 {
        return false;
    }
    let busy = START.get() != (received, sent);
    if busy && WAITED.get() < cap {
        WAITED.set(WAITED.get() + 1);
        DEFERRED.set(DEFERRED.get() + 1);
        return true;
    }
    WAITED.set(0);
    false
}

pub(crate) fn open_counter() {
    let mut attr = [0u64; 14];
    attr[0] = 112 << 32;
    attr[1] = 1;
    attr[5] = 1 | 1 << 5 | 1 << 6;
    let fd = unsafe { libc::syscall(libc::SYS_perf_event_open, attr.as_ptr(), 0, -1, -1, 0) };
    assert!(fd >= 0, "the kernel opened an instruction counter");
    FD.set(fd as i32);
}

pub(crate) fn log_start(calls: usize) {
    LOG.with_borrow_mut(|log| {
        log.clear();
        log.reserve(calls * CALL_FIELDS);
    });
}

pub(crate) fn log_write(path: &str) {
    use std::io::Write as _;
    let mut out = std::io::BufWriter::new(std::fs::File::create(path).expect("the calls' file"));
    LOG.with_borrow(|log| {
        for row in log.chunks_exact(CALL_FIELDS) {
            let line: Vec<String> = row.iter().map(u64::to_string).collect();
            writeln!(out, "{}", line.join(" ")).expect("a row was written");
        }
    });
}

#[inline]
pub(crate) fn from() -> u64 {
    let fd = FD.get();
    if fd >= 0 {
        unsafe { libc::ioctl(fd, ENABLE, 0) };
    }
    super::arm8::ticks()
}

#[inline]
pub(crate) fn to() -> u64 {
    let now = super::arm8::ticks();
    let fd = FD.get();
    if fd >= 0 {
        unsafe { libc::ioctl(fd, DISABLE, 0) };
        let mut value = 0u64;
        let got = unsafe { libc::read(fd, (&raw mut value).cast(), 8) };
        assert_eq!(got, 8, "the counter was read");
        INSTRUCTIONS.set(value);
    }
    now
}

pub(crate) fn called(from: u64, to: u64, work: &WorkBudget, maintained: &Result<Maintained, MaintainError>) {
    let ns = to - from;
    let counted = work.counters();
    let steps = (counted.comparisons
        + counted.coordination_attempts
        + counted.visits
        + counted.updates
        + counted.hashes) as u64;
    let instructions = INSTRUCTIONS.get() - COUNTED.get();
    COUNTED.set(INSTRUCTIONS.get());
    let mut row = [TAG.get(), ns, steps, instructions, 0, 0, 0, 0, 0, 0];
    let mut working = false;
    match maintained {
        Ok(Maintained::Open(report)) => {
            let stages = [report.fills, report.certify, report.reclaim, report.expiry, report.headroom];
            let mut flags = u64::from(report.more_work)
                | u64::from(report.budget_exhausted) << 1
                | u64::from(report.blocked_by_readers_or_io) << 2
                | u64::from(report.evicted > 0) << 13
                | u64::from(report.expired > 0) << 14
                | (report.started_in as u64) << 20
                | report.certify_stall.map_or(0, |stall| stall as u64 + 1) << 24;
            for (at, stage) in stages.iter().enumerate() {
                flags |= u64::from(stage.ran) << (3 + 2 * at) | u64::from(stage.done) << (4 + 2 * at);
            }
            row[4] = flags;
            row[5] = report.fills.visited as u64;
            row[6] = report.reclaim.visited as u64;
            row[7] = report.reclaimed_bytes as u64;
            row[8] = (report.evicted + report.expired) as u64;
            row[9] = report.certify.visited as u64
                | (report.expiry.visited as u64) << 16
                | (report.headroom.visited as u64) << 32;
            working = report.more_work || report.reclaimed_bytes > 0 || report.evicted + report.expired > 0;
        }
        Ok(Maintained::Closed(_)) => row[4] = 1 << 16,
        Err(_) => row[4] = 1 << 15,
    }
    NS.set(NS.get() + ns);
    CALLS.set(CALLS.get() + 1);
    STEPS.set(STEPS.get() + steps);
    WORKING.set(WORKING.get() + u64::from(working));
    LOG.with_borrow_mut(|log| {
        if log.len() + CALL_FIELDS <= log.capacity() {
            log.extend_from_slice(&row);
        }
    });
}

pub(crate) fn marks() -> [u64; 5] {
    [NS.get(), CALLS.get(), WORKING.get(), STEPS.get(), DEFERRED.get()]
}
