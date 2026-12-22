use std::cell::{Cell, RefCell};
use std::io::Read;

const MAX: usize = 4096;

struct List {
    fixed: [[usize; MAX]; 2],
    fixed_len: [usize; 2],
    below: [[usize; MAX]; 2],
    below_len: [usize; 2],
}

thread_local! {
    static LIST: RefCell<List> = const {
        RefCell::new(List { fixed: [[0; MAX]; 2], fixed_len: [0; 2], below: [[0; MAX]; 2], below_len: [0; 2] })
    };
    static STATE: Cell<u8> = const { Cell::new(0) };
    static PACE: Cell<u64> = const { Cell::new(0) };
    static GROUP: Cell<usize> = const { Cell::new(16) };
    static SETTLE: Cell<u64> = const { Cell::new(200) };
    static LEVEL: Cell<u8> = const { Cell::new(1) };
    static AFTER: Cell<u64> = const { Cell::new(64) };
    static RUNS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static TICKS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static SINK: Cell<u64> = const { Cell::new(0x9e37_79b9_7f4a_7c15) };
}

fn number(name: &str, or: u64) -> u64 {
    std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(or)
}

fn digit(byte: u8) -> Option<usize> {
    match byte {
        b'0'..=b'9' => Some(usize::from(byte - b'0')),
        b'a'..=b'f' => Some(usize::from(byte - b'a') + 10),
        _ => None,
    }
}

/// Each row of the `WARM68` file is `END a HEX` for a fixed line address or `END s HEX` for a byte
/// distance below the stack pointer of the poll's caller.
fn load() {
    PACE.set(number("WARM68_PACE", 0));
    GROUP.set(number("WARM68_GROUP", 16) as usize);
    SETTLE.set(number("WARM68_SETTLE", 200));
    LEVEL.set(number("WARM68_LEVEL", 1) as u8);
    AFTER.set(number("WARM68_AFTER", 64));
    let Ok(path) = std::env::var("WARM68") else {
        STATE.set(1);
        println!("WARM68 off");
        return;
    };
    let mut file = std::fs::File::open(&path).expect("the list of data lines");
    let mut chunk = [0u8; 4096];
    let (mut field, mut end, mut kind, mut value) = (0u8, 0usize, b'a', 0usize);
    LIST.with_borrow_mut(|list| loop {
        let got = file.read(&mut chunk).expect("a read of the list");
        if got == 0 {
            break;
        }
        for &byte in &chunk[..got] {
            match (byte, field) {
                (b'\n', _) => {
                    if field == 2 {
                        let at = end & 1;
                        if kind == b's' && list.below_len[at] < MAX {
                            list.below[at][list.below_len[at]] = value;
                            list.below_len[at] += 1;
                        } else if kind == b'a' && list.fixed_len[at] < MAX {
                            list.fixed[at][list.fixed_len[at]] = value & !63;
                            list.fixed_len[at] += 1;
                        }
                    }
                    (field, end, kind, value) = (0, 0, b'a', 0);
                }
                (b' ', _) => field += 1,
                (_, 0) => end = digit(byte).unwrap_or(0),
                (_, 1) => kind = byte,
                (_, _) => value = (value << 4) | digit(byte).unwrap_or(0),
            }
        }
    });
    LIST.with_borrow(|list| {
        println!(
            "WARM68 owner={}+{} client={}+{} level={} pace={} group={} settle={}",
            list.fixed_len[0], list.below_len[0], list.fixed_len[1], list.below_len[1],
            LEVEL.get(), PACE.get(), GROUP.get(), SETTLE.get()
        );
    });
    STATE.set(2);
}

#[inline(never)]
fn spin(count: u64, mut state: u64) -> u64 {
    for _ in 0..count {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
    }
    state
}

#[inline(always)]
fn hint(line: usize, level: u8) {
    // SAFETY: PRFM uses `line` only as the target of a prefetch hint.
    unsafe {
        match level {
            1 => core::arch::asm!("prfm pldl1keep, [{line}]", line = in(reg) line, options(nostack, preserves_flags, readonly)),
            2 => core::arch::asm!("prfm pldl2keep, [{line}]", line = in(reg) line, options(nostack, preserves_flags, readonly)),
            3 => {
                core::ptr::read_volatile(line as *const u8);
            }
            _ => core::arch::asm!("prfm pstl1keep, [{line}]", line = in(reg) line, options(nostack, preserves_flags, readonly)),
        }
    }
}

#[inline(never)]
fn warm(end: usize, sp: usize) {
    if STATE.get() == 0 {
        load();
    }
    if STATE.get() != 2 {
        return;
    }
    let runs = RUNS.with(|runs| runs[end & 1].replace(runs[end & 1].get() + 1)) + 1;
    if runs <= AFTER.get() {
        return;
    }
    let from = super::arm8::ticks();
    let (pace, group, settle, level) = (PACE.get(), GROUP.get().max(1), SETTLE.get(), LEVEL.get());
    let mut sink = SINK.get() | 1;
    LIST.with_borrow(|list| {
        let at = end & 1;
        for lines in list.fixed[at][..list.fixed_len[at]].chunks(group) {
            for &line in lines {
                hint(line, level);
            }
            sink = spin(pace, sink);
        }
        for distances in list.below[at][..list.below_len[at]].chunks(group) {
            for &distance in distances {
                hint(sp.wrapping_sub(distance), level);
                hint(sp.wrapping_sub(distance).wrapping_add(63), level);
            }
            sink = spin(pace, sink);
        }
    });
    sink = spin(settle, sink);
    SINK.set(sink);
    let ticks = TICKS.with(|ticks| {
        let total = ticks[end & 1].get() + (super::arm8::ticks() - from);
        ticks[end & 1].set(total);
        total
    });
    if runs % 400 == 0 {
        println!("WARM68RUN end={end} runs={runs} ticks={ticks}");
    }
}

#[inline(always)]
pub(crate) fn ahead(end: usize) {
    let sp: usize;
    // SAFETY: the instruction copies the stack pointer into a register.
    unsafe {
        core::arch::asm!("mov {sp}, sp", sp = out(reg) sp, options(nomem, nostack, preserves_flags));
    }
    warm(end, sp);
}
