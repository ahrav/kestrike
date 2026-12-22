use std::cell::{Cell, RefCell};

thread_local! {
    static LISTS: RefCell<[Vec<usize>; 2]> = const { RefCell::new([Vec::new(), Vec::new()]) };
    static STATE: Cell<u8> = const { Cell::new(0) };
    static PACE: Cell<u64> = const { Cell::new(30) };
    static GROUP: Cell<usize> = const { Cell::new(16) };
    static SETTLE: Cell<u64> = const { Cell::new(200) };
    static RUNS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static TICKS: [Cell<u64>; 2] = const { [Cell::new(0), Cell::new(0)] };
    static SINK: Cell<u64> = const { Cell::new(0x9e37_79b9_7f4a_7c15) };
}

fn number(name: &str, or: u64) -> u64 {
    std::env::var(name).ok().and_then(|text| text.parse().ok()).unwrap_or(or)
}

fn base() -> usize {
    let exe = std::fs::read_link("/proc/self/exe").expect("the executable's path");
    let exe = exe.to_string_lossy().into_owned();
    let maps = std::fs::read_to_string("/proc/self/maps").expect("the process's maps");
    for line in maps.lines() {
        let mut fields = line.split_whitespace();
        let (Some(range), Some(_), Some(offset)) = (fields.next(), fields.next(), fields.next()) else {
            continue;
        };
        if offset == "00000000" && line.ends_with(&exe) {
            let start = range.split('-').next().expect("a range");
            return usize::from_str_radix(start, 16).expect("a hex address");
        }
    }
    panic!("no mapping of the executable at offset 0");
}

fn load() {
    let Ok(path) = std::env::var("WARM66") else {
        STATE.set(1);
        return;
    };
    let text = std::fs::read_to_string(&path).expect("the list of lines");
    let base = base();
    LISTS.with_borrow_mut(|lists| {
        for line in text.lines() {
            let mut fields = line.split_whitespace();
            let (Some(end), Some(address)) = (fields.next(), fields.next()) else {
                continue;
            };
            let end: usize = end.parse().expect("an end");
            let address = usize::from_str_radix(address.trim_start_matches("0x"), 16).expect("a hex address");
            lists[end & 1].push(base + (address & !63));
        }
        for list in lists.iter_mut() {
            list.sort_unstable();
            list.dedup();
        }
        println!("WARM66 base={base:#x} owner_lines={} client_lines={}", lists[0].len(), lists[1].len());
    });
    PACE.set(number("WARM66_PACE", 30));
    GROUP.set(number("WARM66_GROUP", 16) as usize);
    SETTLE.set(number("WARM66_SETTLE", 200));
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

#[inline(never)]
pub(crate) fn warm(end: usize) {
    if STATE.get() == 0 {
        load();
    }
    if STATE.get() != 2 {
        return;
    }
    let from = super::arm8::ticks();
    let (pace, group, settle) = (PACE.get(), GROUP.get().max(1), SETTLE.get());
    let mut sink = SINK.get() | 1;
    LISTS.with_borrow(|lists| {
        for lines in lists[end & 1].chunks(group) {
            for &line in lines {
                // SAFETY: PRFM uses `line` only as the target of an L2 prefetch hint.
                unsafe {
                    core::arch::asm!("prfm pldl2keep, [{line}]", line = in(reg) line, options(nostack, preserves_flags, readonly));
                }
            }
            sink = spin(pace, sink);
        }
    });
    sink = spin(settle, sink);
    SINK.set(sink);
    let runs = RUNS.with(|runs| runs[end & 1].replace(runs[end & 1].get() + 1)) + 1;
    let ticks = TICKS.with(|ticks| {
        let total = ticks[end & 1].get() + (super::arm8::ticks() - from);
        ticks[end & 1].set(total);
        total
    });
    if runs % 400 == 0 {
        println!("WARM66RUN end={end} runs={runs} ticks={ticks}");
    }
}
