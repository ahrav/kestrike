//! Research arm of bet 26 of the outside seat outside-explore-hit-ns; kept on no branch.
//!
//! The schedules of the pair's loop. `ORDER` names the order of the record classes, `FLIGHTS` caps the GETs in
//! flight, and `GAP`, `LINK`, `CLIENT` and `DISK` say in which turns the pair's turn is a whole one and in which
//! an actor stands still. Every draw comes from one generator seeded at a pass's start, so a run repeats.
//! Each end's timed polls are booked to the class of the GET admitted last and to busy or quiet polls.

use std::cell::Cell;

/// The record classes, and one more slot for polls ahead of the first GET.
pub(crate) const CLASSES: usize = 5;
const FIELDS: usize = 4;

/// When an actor acts: in every turn, in the turns `turn % n == at`, or in a drawn one turn of `n`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum When {
    Always,
    Fixed(u64, u64),
    Drawn(u64),
}

thread_local! {
    /// 0: the plan's own draw. 1: the weighted records in rotation. 2: a drawn order of them in each block.
    pub(crate) static ORDER: Cell<u64> = const { Cell::new(0) };
    /// The most GETs in flight; 0 leaves the client's own bound.
    pub(crate) static FLIGHTS: Cell<u64> = const { Cell::new(0) };
    /// The pair's turn with no controller round, which the schedules below need.
    pub(crate) static BARE: Cell<bool> = const { Cell::new(false) };
    /// Whether a turn is a whole one; in the others the two ends poll and the link and the disk stand still.
    pub(crate) static GAP: Cell<When> = const { Cell::new(When::Always) };
    pub(crate) static LINK: Cell<When> = const { Cell::new(When::Always) };
    pub(crate) static CLIENT: Cell<When> = const { Cell::new(When::Always) };
    pub(crate) static DISK: Cell<When> = const { Cell::new(When::Always) };
    static STATE: Cell<u64> = const { Cell::new(0x9e37_79b9_7f4a_7c15) };
    /// The class of the GET admitted last.
    pub(crate) static CLASS: Cell<usize> = const { Cell::new(CLASSES - 1) };
    /// Datagrams the client's end handed to the link and took from it.
    pub(crate) static CLIENT_MOVED: Cell<u64> = const { Cell::new(0) };
    /// For each end and class: ticks and count of the busy polls, ticks and count of the quiet ones.
    static SUMS: [Cell<u64>; 2 * CLASSES * FIELDS] = const { [const { Cell::new(0) }; 2 * CLASSES * FIELDS] };
    /// Turns of each kind in the pass: whole, gap.
    /// What an extra iteration runs: bit 0 the client's poll, bit 1 the owner's poll, bit 2 a spin of scalar work.
    pub(crate) static EXTRA: Cell<u64> = const { Cell::new(3) };
    /// The count of busy polls of each end since the last admission.
    static STAGE: [Cell<usize>; 2] = const { [const { Cell::new(0) }; 2] };
    /// For each end and each of its first eight busy polls of a GET: ticks and count.
    static STAGES: [Cell<u64>; 2 * 8 * 2] = const { [const { Cell::new(0) }; 2 * 8 * 2] };
    pub(crate) static TURNS: [Cell<u64>; 2] = const { [const { Cell::new(0) }; 2] };
}

fn splitmix(state: u64) -> (u64, u64) {
    let state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
    let mut z = state;
    z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    (state, z ^ (z >> 31))
}

#[inline]
pub(crate) fn draw() -> u64 {
    let (state, value) = splitmix(STATE.get());
    STATE.set(state);
    value
}

#[inline]
pub(crate) fn acts(when: When, turn: u64) -> bool {
    match when {
        When::Always => true,
        When::Fixed(n, at) => turn % n == at,
        When::Drawn(n) => draw() % n == 0,
    }
}

/// `text` as a rule: empty or `0` for every turn, `fN` or `fN+A` for the turns `turn % N == A`, `rN` for a drawn
/// one turn of `N`.
fn when(text: &str) -> When {
    let number = |text: &str| text.parse::<u64>().expect("a count of turns");
    match text.split_at_checked(1) {
        None | Some(("0", "")) => When::Always,
        Some(("f", rest)) => match rest.split_once('+') {
            Some((n, at)) => When::Fixed(number(n).max(1), number(at)),
            None => When::Fixed(number(rest).max(1), 0),
        },
        Some(("r", rest)) => When::Drawn(number(rest).max(1)),
        _ => panic!("a rule is 0, fN, fN+A or rN, not {text:?}"),
    }
}

/// Reads `PAIRPROF_ORDER`, `PAIRPROF_FLIGHTS`, `PAIRPROF_BARE26` and `PAIRPROF_JITTER=GAP:LINK:CLIENT:DISK`.
pub(crate) fn from_env() {
    let var = |name: &str| std::env::var(name).ok();
    let number = |name: &str| var(name).and_then(|text| text.parse().ok()).unwrap_or(0);
    ORDER.set(number("PAIRPROF_ORDER"));
    FLIGHTS.set(number("PAIRPROF_FLIGHTS"));
    let jitter = var("PAIRPROF_JITTER").unwrap_or_default();
    let mut rules = jitter.split(':').map(when);
    for cell in [&GAP, &LINK, &CLIENT, &DISK] {
        cell.set(rules.next().unwrap_or(When::Always));
    }
    let jittered = [&GAP, &LINK, &CLIENT, &DISK].iter().any(|cell| cell.get() != When::Always);
    BARE.set(number("PAIRPROF_BARE26") == 1 || jittered);
    EXTRA.set(var("PAIRPROF_EXTRA").and_then(|text| text.parse().ok()).unwrap_or(3));
    warm_from_env();
    println!(
        "PAIRPROF26 order={} flights={} bare={} extra={} gap={:?} link={:?} client={:?} disk={:?}",
        ORDER.get(),
        FLIGHTS.get(),
        BARE.get(),
        EXTRA.get(),
        GAP.get(),
        LINK.get(),
        CLIENT.get(),
        DISK.get()
    );
}

/// Request `i`'s record under `ORDER`, among the records `weights` gives a weight; `drawn` is the plan's own.
pub(crate) fn record(weights: &[u64], seed: u64, i: u64, drawn: usize) -> usize {
    let order = ORDER.get();
    if order == 0 {
        return drawn;
    }
    let mut classes = [0_usize; 8];
    let mut count = 0;
    for (n, &weight) in weights.iter().enumerate() {
        if weight != 0 {
            classes[count] = n;
            count += 1;
        }
    }
    let (block, at) = (i / count as u64, (i % count as u64) as usize);
    if order == 2 {
        let mut state = seed.wrapping_mul(0x2545_f491_4f6c_dd1d).wrapping_add(block);
        for last in (1..count).rev() {
            let (next, value) = splitmix(state);
            state = next;
            classes.swap(last, (value % (last as u64 + 1)) as usize);
        }
    }
    classes[at]
}

/// Books one timed poll of `end` (0 the owner, 1 the client).
#[inline]
pub(crate) fn book(end: usize, busy: bool, ticks: u64) {
    if busy {
        STAGE.with(|stage| {
            let at = (end * 8 + stage[end].get().min(7)) * 2;
            stage[end].set(stage[end].get() + 1);
            STAGES.with(|sums| {
                sums[at].set(sums[at].get() + ticks);
                sums[at + 1].set(sums[at + 1].get() + 1);
            });
        });
    }
    let at = (end * CLASSES + CLASS.get()) * FIELDS + if busy { 0 } else { 2 };
    SUMS.with(|sums| {
        sums[at].set(sums[at].get() + ticks);
        sums[at + 1].set(sums[at + 1].get() + 1);
    });
}

/// Seeds the generator and zeroes the sums, at a pass's start.
pub(crate) fn reset(seed: u64) {
    STATE.set(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) ^ 0x5851_f42d_4c95_7f2d);
    SUMS.with(|sums| sums.iter().for_each(|sum| sum.set(0)));
    TURNS.with(|turns| turns.iter().for_each(|turn| turn.set(0)));
    CLIENT_MOVED.set(0);
    WARM_TICKS.set(0);
    WARM_RUNS.set(0);
    CLASS.set(CLASSES - 1);
    STAGES.with(|sums| sums.iter().for_each(|sum| sum.set(0)));
    admitted(CLASSES - 1);
}

/// Marks an admission of a GET of `class`: the polls behind it are booked to it, from its first busy poll.
pub(crate) fn admitted(class: usize) {
    CLASS.set(class);
    STAGE.with(|stage| stage.iter().for_each(|count| count.set(0)));
}

/// The spin of an extra iteration: scalar work on general registers and no load or store of the pair's memory.
#[inline(never)]
pub(crate) fn spin(count: u64) {
    let mut x = STATE.get() | 1;
    for _ in 0..count {
        x = std::hint::black_box(x)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
    }
    std::hint::black_box(x);
}

/// One line a class that held a poll: its GETs, and each end's busy and quiet ticks and polls.
pub(crate) fn report(arm: &str, pass: u64, gets: &[u64]) {
    let (whole, gap) = TURNS.with(|turns| (turns[0].get(), turns[1].get()));
    println!(
        "PAIRPROF26 arm={arm} pass={pass} whole_turns={whole} gap_turns={gap} warm_runs={} warm_ticks={}",
        WARM_RUNS.get(),
        WARM_TICKS.get()
    );
    STAGES.with(|sums| {
        for end in 0..2 {
            let text = (0..8)
                .map(|stage| (sums[(end * 8 + stage) * 2].get(), sums[(end * 8 + stage) * 2 + 1].get()))
                .filter(|(_, polls)| *polls != 0)
                .map(|(ticks, polls)| format!("{:.1}:{polls}", ticks as f64 / polls as f64))
                .collect::<Vec<_>>()
                .join(",");
            println!("PAIRPROF26S arm={arm} pass={pass} end={end} stages={text}");
        }
    });
    SUMS.with(|sums| {
        for class in 0..CLASSES {
            let of = |end: usize, field: usize| sums[(end * CLASSES + class) * FIELDS + field].get();
            if (0..2).all(|end| of(end, 1) + of(end, 3) == 0) {
                continue;
            }
            println!(
                "PAIRPROF26 arm={arm} pass={pass} class={class} gets={} owner_busy_ticks={} owner_busy_polls={} owner_quiet_ticks={} owner_quiet_polls={} client_busy_ticks={} client_busy_polls={} client_quiet_ticks={} client_quiet_polls={}",
                gets.get(class).copied().unwrap_or(0),
                of(0, 0),
                of(0, 1),
                of(0, 2),
                of(0, 3),
                of(1, 0),
                of(1, 1),
                of(1, 2),
                of(1, 3),
            );
        }
    });
}

/// A spin of scalar work on three registers, with no load and no store.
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

/// The tree's kernels of a hit's data stage, each timed alone by the processor's counter behind an ISB, behind a
/// spin on registers of each length of `GAPKERN_GAPS` (iterations, comma separated). `GAPKERN_ORDER` is the
/// order of the kernels in a round, one digit each: 0 the checksum of `GAPKERN_BYTES + 512` bytes, 1 the DATA
/// digest of `GAPKERN_BYTES` bytes, 2 two SHA-256 chains of four blocks in one pass, 3 one such chain, 4 a copy
/// of `GAPKERN_BYTES` bytes. Prints the middle ns of each place of the round for each gap.
pub(crate) fn gapkern() {
    use super::data_hash::DataHash;
    use super::sha_lanes::{Block, Lanes, lone};
    use crate::storage::record::Crc32c;
    use std::hint::black_box;
    let text = |name: &str, default: &str| std::env::var(name).unwrap_or_else(|_| default.to_owned());
    let rounds: usize = text("GAPKERN_ROUNDS", "20000").parse().expect("a count of rounds");
    let bytes: usize = text("GAPKERN_BYTES", "8192").parse().expect("a count of bytes");
    let gaps: Vec<u64> = text("GAPKERN_GAPS", "0,1000,4000,16000")
        .split(',')
        .map(|gap| gap.parse().expect("a gap"))
        .collect();
    let order: Vec<u8> = text("GAPKERN_ORDER", "0123401234").bytes().map(|digit| digit - b'0').collect();
    let body: Vec<u8> = (0..bytes as u32 + 512)
        .map(|i| (i.wrapping_mul(2_654_435_761) >> 24) as u8)
        .collect();
    let crc = Crc32c::detect();
    let hash = DataHash::new([7; 16]);
    let lanes = Lanes::detect();
    let blocks: Vec<Block> = (0..4).map(|n| [n as u8 + 1; 64]).collect();
    let mut target = vec![0_u8; bytes];
    let mut sink = 0_u64;
    println!("GAPKERN bytes={bytes} rounds={rounds} order={}", text("GAPKERN_ORDER", "0123401234"));
    for gap in gaps {
        let mut spent: Vec<Vec<u64>> = order.iter().map(|_| Vec::with_capacity(rounds)).collect();
        let mut stamps = vec![0_u64; order.len() + 1];
        let mut spun = 0_u64;
        for round in 0..rounds + 64 {
            let from = super::arm8::ticks();
            sink ^= spin_registers(gap, sink | 1);
            stamps[0] = super::arm8::ticks();
            for (place, kernel) in order.iter().enumerate() {
                sink ^= match kernel {
                    0 => u64::from(crc.checksum(black_box(&body[..bytes + 512]))),
                    1 => u64::from(hash.digest([black_box(&body[..bytes]), &[]])[0]),
                    2 => {
                        let mut states = [[1_u32; 8], [2_u32; 8]];
                        lanes.pair(&mut states, [black_box(&blocks[..]), &blocks[..]]);
                        u64::from(states[0][0] ^ states[1][0])
                    }
                    3 => {
                        let mut state = [3_u32; 8];
                        lone(&mut state, black_box(&blocks[..]));
                        u64::from(state[0])
                    }
                    _ => {
                        target.copy_from_slice(black_box(&body[..bytes]));
                        u64::from(target[black_box(100)])
                    }
                };
                stamps[place + 1] = super::arm8::ticks();
            }
            if round >= 64 {
                spun += stamps[0] - from;
                for place in 0..order.len() {
                    spent[place].push(stamps[place + 1] - stamps[place]);
                }
            }
        }
        let middles: Vec<String> = spent
            .iter_mut()
            .map(|times| {
                times.sort_unstable();
                format!("{}", times[rounds / 2])
            })
            .collect();
        println!(
            "GAPKERN gap={gap} spin_ns={:.0} middle_ns={}",
            spun as f64 / rounds as f64,
            middles.join(",")
        );
    }
    black_box(sink);
}

thread_local! {
    /// The bytes a keep-warm burst reads, and its scratch buffer.
    pub(crate) static WARM_BYTES: Cell<usize> = const { Cell::new(0) };
    static SCRATCH: std::cell::RefCell<Vec<u8>> = const { std::cell::RefCell::new(Vec::new()) };
    pub(crate) static WARM_TICKS: Cell<u64> = const { Cell::new(0) };
    pub(crate) static WARM_RUNS: Cell<u64> = const { Cell::new(0) };
}

/// Reads `PAIRPROF_WARM`, the bytes of a keep-warm burst, and makes its scratch buffer.
pub(crate) fn warm_from_env() {
    let bytes: usize = std::env::var("PAIRPROF_WARM")
        .ok()
        .and_then(|text| text.parse().ok())
        .unwrap_or(0);
    WARM_BYTES.set(bytes & !63);
    SCRATCH.with_borrow_mut(|scratch| *scratch = (0..bytes).map(|i| i as u8).collect());
    println!("PAIRPROF26 warm_bytes={}", WARM_BYTES.get());
}

/// A keep-warm burst: an XOR on vector registers over the scratch buffer, which loads every byte of it into a
/// vector register and stores nothing. Timed apart.
#[inline(never)]
pub(crate) fn warm() {
    use core::arch::aarch64::{veorq_u8, vdupq_n_u8, vgetq_lane_u64, vld1q_u8, vreinterpretq_u64_u8};
    let bytes = WARM_BYTES.get();
    if bytes == 0 {
        return;
    }
    let from = super::arm8::ticks();
    SCRATCH.with_borrow(|scratch| {
        // SAFETY: every load reads 16 bytes inside the first `bytes` bytes of the scratch buffer, a multiple of 64.
        let value = unsafe {
            let (mut a, mut b, mut c, mut d) = (vdupq_n_u8(0), vdupq_n_u8(0), vdupq_n_u8(0), vdupq_n_u8(0));
            for chunk in scratch[..bytes].chunks_exact(64) {
                a = veorq_u8(a, vld1q_u8(chunk.as_ptr()));
                b = veorq_u8(b, vld1q_u8(chunk.as_ptr().add(16)));
                c = veorq_u8(c, vld1q_u8(chunk.as_ptr().add(32)));
                d = veorq_u8(d, vld1q_u8(chunk.as_ptr().add(48)));
            }
            let all = vreinterpretq_u64_u8(veorq_u8(veorq_u8(a, b), veorq_u8(c, d)));
            vgetq_lane_u64(all, 0) ^ vgetq_lane_u64(all, 1)
        };
        std::hint::black_box(value);
    });
    WARM_TICKS.set(WARM_TICKS.get() + (super::arm8::ticks() - from));
    WARM_RUNS.set(WARM_RUNS.get() + 1);
}
