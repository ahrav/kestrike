use std::cell::{Cell, RefCell};

// Switches of the research harness, read from the environment by `from_env`:
// PAIRPROF_WORDS=1 makes every copy of the simulated link, the simulated disk and the replays a copy on
// general registers. PAIRPROF_KTIME=1 times each call of the checksum's fold and of the DATA digest.
// PAIRPROF_AHEAD27=KIND:COUNT runs, ahead of each timed poll of a replay, a register-only spin of COUNT
// iterations (KIND 1) or COUNT vector reads of an 8,192-byte scratch buffer (KIND 2).

/// Kernels with a timer: 0 the checksum's fold, 1 the DATA digest, 2 the checksum's fold with a copy.
pub(crate) const KINDS: usize = 3;
/// Inputs below this length run with no timer.
const FLOOR: usize = 1024;
/// Inputs of this length or more are booked to a kind's second bucket.
const SPLIT: usize = 12_000;

thread_local! {
    pub(crate) static WORDS: Cell<bool> = const { Cell::new(false) };
    pub(crate) static KTIME: Cell<bool> = const { Cell::new(false) };
    static SUMS: [[[Cell<u64>; 3]; 2]; KINDS] = const { [const { [const { [const { Cell::new(0) }; 3] }; 2] }; KINDS] };
    static AHEAD: Cell<(u8, u64)> = const { Cell::new((0, 0)) };
    static KEEP: Cell<(usize, u64)> = const { Cell::new((0, 0)) };
    static AHEAD_TICKS: Cell<u64> = const { Cell::new(0) };
    static AHEAD_RUNS: Cell<u64> = const { Cell::new(0) };
    static SINK: Cell<u64> = const { Cell::new(1) };
    static SCRATCH: RefCell<Vec<u8>> = const { RefCell::new(Vec::new()) };
}

pub(crate) fn from_env() {
    let set = |name: &str| std::env::var(name).is_ok_and(|value| value == "1");
    WORDS.set(set("PAIRPROF_WORDS"));
    KTIME.set(set("PAIRPROF_KTIME"));
    let ahead = std::env::var("PAIRPROF_AHEAD27").unwrap_or_else(|_| "0:0".into());
    let mut fields = ahead.split(':');
    let kind = fields.next().expect("KIND");
    let count = fields.next().expect("COUNT");
    let bytes: usize = fields.next().map_or(0, |text| text.parse().expect("BYTES"));
    let every: u64 = fields.next().map_or(0, |text| text.parse().expect("EVERY"));
    assert!(bytes <= 8192 && bytes % 64 == 0, "BYTES is a multiple of 64 up to 8,192");
    KEEP.set((bytes, every));
    AHEAD.set((kind.parse().expect("a kind"), count.parse().expect("a count")));
    SCRATCH.with_borrow_mut(|scratch| *scratch = (0..8192_usize).map(|i| i as u8).collect());
    println!(
        "PAIRPROF27 words={} ktime={} ahead={}:{} keep={}:{}",
        u8::from(WORDS.get()),
        u8::from(KTIME.get()),
        AHEAD.get().0,
        AHEAD.get().1,
        KEEP.get().0,
        KEEP.get().1
    );
}

pub(crate) fn reset() {
    SUMS.with(|sums| sums.iter().flatten().flatten().for_each(|sum| sum.set(0)));
    AHEAD_TICKS.set(0);
    AHEAD_RUNS.set(0);
}

/// One line a pass: for each kind and bucket the calls, the ticks and the bytes, and the doses ahead of polls.
pub(crate) fn report(arm: &str, pass: u64) {
    let mut line = format!("PAIRPROF27 arm={arm} pass={pass}");
    SUMS.with(|sums| {
        for (kind, name) in ["crc", "digest", "crccopy"].iter().enumerate() {
            for (bucket, size) in ["small", "large"].iter().enumerate() {
                let [ticks, calls, bytes] = &sums[kind][bucket];
                line.push_str(&format!(
                    " {name}_{size}_calls={} {name}_{size}_ticks={} {name}_{size}_bytes={}",
                    calls.get(),
                    ticks.get(),
                    bytes.get()
                ));
            }
        }
    });
    println!("{line} ahead_runs={} ahead_ticks={}", AHEAD_RUNS.get(), AHEAD_TICKS.get());
}

/// Runs `run`, a kernel of `kind` over `bytes` bytes, and books its ticks when the timers are on.
#[inline(always)]
pub(crate) fn timed<R>(kind: usize, bytes: usize, run: impl FnOnce() -> R) -> R {
    if !KTIME.get() || bytes < FLOOR {
        return run();
    }
    let from = super::arm8::ticks();
    let out = run();
    let spent = super::arm8::ticks() - from;
    SUMS.with(|sums| {
        let [ticks, calls, sum] = &sums[kind][usize::from(bytes >= SPLIT)];
        ticks.set(ticks.get() + spent);
        calls.set(calls.get() + 1);
        sum.set(sum.get() + bytes as u64);
    });
    out
}

#[inline(never)]
fn spin_registers(count: u64, x: u64) -> u64 {
    let out: u64;
    // SAFETY: the loop reads and writes its three registers alone.
    unsafe {
        core::arch::asm!(
            "cbz {n}, 3f",
            "2:",
            "mul {x}, {x}, {m}",
            "add {x}, {x}, #1",
            "subs {n}, {n}, #1",
            "b.ne 2b",
            "3:",
            n = inout(reg) count => _,
            x = inout(reg) x => out,
            m = in(reg) 6_364_136_223_846_793_005_u64,
            options(nomem, nostack),
        );
    }
    out
}

#[inline(never)]
fn vector_read(bytes: &[u8]) -> u64 {
    use core::arch::aarch64::{vdupq_n_u8, veorq_u8, vgetq_lane_u64, vld1q_u8, vreinterpretq_u64_u8};
    // SAFETY: every load reads 16 bytes inside a 64-byte chunk of `bytes`.
    unsafe {
        let (mut a, mut b, mut c, mut d) = (vdupq_n_u8(0), vdupq_n_u8(0), vdupq_n_u8(0), vdupq_n_u8(0));
        for chunk in bytes.chunks_exact(64) {
            a = veorq_u8(a, vld1q_u8(chunk.as_ptr()));
            b = veorq_u8(b, vld1q_u8(chunk.as_ptr().add(16)));
            c = veorq_u8(c, vld1q_u8(chunk.as_ptr().add(32)));
            d = veorq_u8(d, vld1q_u8(chunk.as_ptr().add(48)));
        }
        let all = vreinterpretq_u64_u8(veorq_u8(veorq_u8(a, b), veorq_u8(c, d)));
        vgetq_lane_u64(all, 0) ^ vgetq_lane_u64(all, 1)
    }
}

#[inline(never)]
fn vector_registers(passes: u64) -> u64 {
    let out: u64;
    // SAFETY: the loop reads and writes the registers it names alone.
    unsafe {
        core::arch::asm!(
            "cbz {n}, 3f",
            "2:",
            "eor v0.16b, v0.16b, v20.16b", "eor v1.16b, v1.16b, v21.16b", "eor v2.16b, v2.16b, v22.16b",
            "eor v3.16b, v3.16b, v23.16b", "eor v4.16b, v4.16b, v20.16b", "eor v5.16b, v5.16b, v21.16b",
            "eor v6.16b, v6.16b, v22.16b", "eor v7.16b, v7.16b, v23.16b", "eor v16.16b, v16.16b, v20.16b",
            "eor v17.16b, v17.16b, v21.16b", "eor v18.16b, v18.16b, v22.16b", "eor v19.16b, v19.16b, v23.16b",
            "subs {n}, {n}, #1",
            "b.ne 2b",
            "3:",
            "fmov {out}, d0",
            n = inout(reg) passes => _,
            out = out(reg) out,
            out("v0") _, out("v1") _, out("v2") _, out("v3") _, out("v4") _, out("v5") _,
            out("v6") _, out("v7") _, out("v16") _, out("v17") _, out("v18") _, out("v19") _,
            out("v20") _, out("v21") _, out("v22") _, out("v23") _,
            options(nomem, nostack),
        );
    }
    out
}

/// The dose ahead of a timed poll of a replay.
#[inline]
pub(crate) fn ahead() {
    let (kind, count) = AHEAD.get();
    if kind == 0 {
        return;
    }
    dose(kind, count);
}

#[inline(never)]
fn dose(kind: u8, count: u64) {
    let from = super::arm8::ticks();
    if kind == 3 || kind == 4 {
        let (bytes, every) = KEEP.get();
        SCRATCH.with_borrow(|scratch| {
            let (mut sink, mut left) = (SINK.get() | 1, count);
            while left > 0 {
                let run = left.min(every.max(1));
                sink = spin_registers(run, sink);
                left -= run;
                if left > 0 {
                    if kind == 4 {
                        sink ^= vector_registers(bytes as u64 / 64);
                    } else {
                        sink ^= vector_read(std::hint::black_box(&scratch[..bytes]));
                    }
                }
            }
            SINK.set(sink);
        });
    } else if kind == 1 {
        SINK.set(spin_registers(count, SINK.get() | 1));
    } else {
        SCRATCH.with_borrow(|scratch| {
            let mut sink = SINK.get();
            for _ in 0..count {
                sink ^= vector_read(std::hint::black_box(scratch));
            }
            SINK.set(sink);
        });
    }
    AHEAD_TICKS.set(AHEAD_TICKS.get() + (super::arm8::ticks() - from));
    AHEAD_RUNS.set(AHEAD_RUNS.get() + 1);
}

/// Copies `len` bytes through general registers: 64 bytes a pass, then the tail a byte at a time.
///
/// # Safety
///
/// `from` is valid for `len` bytes of reads and `to` for `len` bytes of writes, and the ranges do not overlap.
#[inline(never)]
pub(crate) unsafe fn copy_words(to: *mut u8, from: *const u8, len: usize) {
    let whole = len & !63;
    // SAFETY: the loop reads and writes `whole` bytes, 64 a pass, inside the ranges the caller vouches for.
    unsafe {
        if whole != 0 {
            core::arch::asm!(
                "2:",
                "ldp {a}, {b}, [{s}]",
                "ldp {c}, {d}, [{s}, #16]",
                "ldp {e}, {f}, [{s}, #32]",
                "ldp {g}, {h}, [{s}, #48]",
                "add {s}, {s}, #64",
                "stp {a}, {b}, [{t}]",
                "stp {c}, {d}, [{t}, #16]",
                "stp {e}, {f}, [{t}, #32]",
                "stp {g}, {h}, [{t}, #48]",
                "add {t}, {t}, #64",
                "cmp {s}, {end}",
                "b.lo 2b",
                s = inout(reg) from => _,
                t = inout(reg) to => _,
                end = in(reg) from.add(whole),
                a = out(reg) _, b = out(reg) _, c = out(reg) _, d = out(reg) _,
                e = out(reg) _, f = out(reg) _, g = out(reg) _, h = out(reg) _,
                options(nostack),
            );
        }
        for at in whole..len {
            to.add(at).write_volatile(from.add(at).read_volatile());
        }
    }
}

/// Copies `len` bytes, on general registers when `WORDS` is set.
///
/// # Safety
///
/// `from` is valid for `len` bytes of reads and `to` for `len` bytes of writes, and the ranges do not overlap.
#[inline]
pub(crate) unsafe fn copy(to: *mut u8, from: *const u8, len: usize) {
    // SAFETY: the caller's contract is that of both copies.
    unsafe {
        if WORDS.get() {
            copy_words(to, from, len);
        } else {
            std::ptr::copy_nonoverlapping(from, to, len);
        }
    }
}

#[inline]
pub(crate) fn copy_slice(to: &mut [u8], from: &[u8]) {
    assert_eq!(to.len(), from.len());
    // SAFETY: two slices of one length, and a shared and a unique borrow do not overlap.
    unsafe { copy(to.as_mut_ptr(), from.as_ptr(), from.len()) }
}

#[inline]
pub(crate) fn extend(out: &mut Vec<u8>, bytes: &[u8]) {
    if !WORDS.get() {
        return out.extend_from_slice(bytes);
    }
    out.reserve(bytes.len());
    // SAFETY: the reserve leaves `bytes.len()` writable bytes behind the vector's length, which the copy fills.
    unsafe {
        copy_words(out.as_mut_ptr().add(out.len()), bytes.as_ptr(), bytes.len());
        out.set_len(out.len() + bytes.len());
    }
}

#[inline]
pub(crate) fn to_vec(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    extend(&mut out, bytes);
    out
}

/// Whether two slices hold the same bytes, compared a word at a time on general registers when `WORDS` is set.
#[inline]
pub(crate) fn equal(left: &[u8], right: &[u8]) -> bool {
    if !WORDS.get() {
        return left == right;
    }
    if left.len() != right.len() {
        return false;
    }
    let (mut at, mut differ) = (0, 0_u64);
    while at + 8 <= left.len() {
        let a = u64::from_le_bytes(left[at..at + 8].try_into().unwrap());
        let b = u64::from_le_bytes(right[at..at + 8].try_into().unwrap());
        differ |= std::hint::black_box(a ^ b);
        at += 8;
    }
    while at < left.len() {
        differ |= u64::from(std::hint::black_box(left[at] ^ right[at]));
        at += 1;
    }
    differ == 0
}
