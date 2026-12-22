// Usage: chase [SIZE_MIB [SECONDS [HUGE [STORE [SPIN]]]]]
use std::time::Instant;

extern "C" {
    fn mmap(addr: *mut u8, len: usize, prot: i32, flags: i32, fd: i32, off: i64) -> *mut u8;
    fn madvise(addr: *mut u8, len: usize, advice: i32) -> i32;
}

const PROT_RW: i32 = 3;
const MAP_PRIVATE_ANON: i32 = 0x22;
const MADV_HUGEPAGE: i32 = 14;

fn map(len: usize, huge: bool) -> *mut u8 {
    let raw = unsafe { mmap(std::ptr::null_mut(), len + (2 << 20), PROT_RW, MAP_PRIVATE_ANON, -1, 0) };
    assert!(raw as isize != -1, "mmap failed");
    let base = ((raw as usize + (2 << 20) - 1) & !((2 << 20) - 1)) as *mut u8;
    if huge {
        unsafe { madvise(base, len, MADV_HUGEPAGE) };
    }
    base
}

fn next(state: &mut u64) -> u64 {
    *state ^= *state << 13;
    *state ^= *state >> 7;
    *state ^= *state << 17;
    *state
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mib: f64 = args.get(1).and_then(|v| v.parse().ok()).unwrap_or(32.0);
    let secs: f64 = args.get(2).and_then(|v| v.parse().ok()).unwrap_or(1.0);
    let huge = args.get(3).map(|v| v == "1").unwrap_or(true);
    let store = args.get(4).map(|v| v == "1").unwrap_or(false);
    let spin: u32 = args.get(5).and_then(|v| v.parse().ok()).unwrap_or(0);
    let zero = std::hint::black_box(0u64);
    let len = ((mib * 1048576.0) as usize) & !4095;
    let lines = len / 64;
    let base = map(len, huge);
    let mut order: Vec<u32> = (0..lines as u32).collect();
    let mut state = 0x9e37_79b9_7f4a_7c15u64 ^ (len as u64);
    let mut i = lines - 1;
    while i > 0 {
        let j = (next(&mut state) % i as u64) as usize;
        order.swap(i, j);
        i -= 1;
    }
    for at in 0..lines {
        let to = order[(at + 1) % lines] as usize;
        unsafe { *(base.add(order[at] as usize * 64) as *mut u64) = to as u64 };
    }
    drop(order);
    let mut at = 0usize;
    for _ in 0..lines.min(32_000_000) {
        at = unsafe { *(base.add(at * 64) as *const u64) } as usize;
    }
    let mut loads = 0u64;
    let start = Instant::now();
    let mut spent;
    loop {
        for _ in 0..1_000_000 {
            if store {
                unsafe { *(base.add(at * 64 + 8) as *mut u64) = loads };
            }
            let mut held = unsafe { *(base.add(at * 64) as *const u64) };
            let seen = held;
            for _ in 0..spin {
                next(&mut held);
            }
            at = (seen ^ (held & zero)) as usize;
        }
        loads += 1_000_000;
        spent = start.elapsed().as_secs_f64();
        if spent >= secs {
            break;
        }
    }
    let rollup = std::fs::read_to_string("/proc/self/smaps_rollup").unwrap_or_default();
    let field = |name: &str| {
        rollup
            .lines()
            .find(|l| l.starts_with(name))
            .and_then(|l| l.split_whitespace().nth(1))
            .unwrap_or("na")
            .to_owned()
    };
    println!(
        "CHASE66 mib={} huge={} store={} spin={} loads={} ns_per_load={:.2} anon_huge_kb={} rss_kb={} end={}",
        mib,
        huge as u8,
        store as u8,
        spin,
        loads,
        spent * 1e9 / loads as f64,
        field("AnonHugePages"),
        field("Rss"),
        at
    );
}
