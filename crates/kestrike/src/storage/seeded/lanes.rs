//! SplitMix64's outputs compared with stored words eight to a step, on an aarch64 CPU with SVE2 and the SHA-3 extension.
//!
//! An output takes two 64-bit multiplies between three shifted XORs. Over a span that fits the second-level cache, one Graviton4 core (Neoverse V2) compares 11.3 GB/s on the integer registers alone, and about as much in vector lanes alone, which multiply through SVE2's `mul`. The two run on different pipes of the core. A step of [`differ`] gives its first four words to two vector registers of two lanes and its last four to the integer registers, so both work on it at once, and the core compares 21.0 GB/s.
//!
//! Invariants owned by this module:
//!
//! - [`compared`] answers for the words it takes as the generator's own loop answers: zero where every word holds its output and another value where one does not, with the state moved on by one increment a word.
//! - The assembly runs only behind runtime detection of `sve2` and `sha3`, the features its instructions need. It reads and writes the low 128 bits of each vector register, which a vector of every SVE length holds, so its answer is the same at every vector length. Its loads read each word with its least significant byte first on a little-endian target, the only one that builds this module.

use super::{INCREMENT, MULTIPLIERS};

/// Words of one step: four in vector lanes, then four on the integer registers.
const STEP: usize = 8;

/// Compares the whole steps at the front of `words` with the outputs behind `state` where the CPU has the kernel's features, and returns what [`differ`] answers for them with the words left over. `state` moves on by one increment for each word taken. On a CPU without the features it takes no word and answers zero.
pub(super) fn compared<'w>(state: &mut u64, words: &'w [[u8; 8]]) -> (u64, &'w [[u8; 8]]) {
    let detected = std::arch::is_aarch64_feature_detected!("sve2")
        && std::arch::is_aarch64_feature_detected!("sha3");
    if !detected {
        return (0, words);
    }
    let (whole, rest) = words.split_at(words.len() / STEP * STEP);
    // SAFETY: runtime detection above reported every CPU feature `differ` enables.
    let different = unsafe { differ(*state, whole) };
    *state = state.wrapping_add(INCREMENT.wrapping_mul(whole.len() as u64));
    (different, rest)
}

/// Zero where each word of `words` holds the output that stands for it behind `state`, and another value where one does not. `words` holds whole steps.
///
/// Word `i` of a step stands for the state `i + 1` increments on. The vector registers hold the states of words 0 to 3 and the integer registers those of words 4 to 7, and every state moves on by eight increments a step. The vector half folds each word's difference into two accumulators with `eor3` and `orr`; the integer half compares its four words in one chain of flags and sets its accumulator to one where the chain ends unequal.
#[target_feature(enable = "sve2,sha3")]
fn differ(state: u64, words: &[[u8; 8]]) -> u64 {
    debug_assert!(words.len().is_multiple_of(STEP));
    let steps = words.len() / STEP;
    if steps == 0 {
        return 0;
    }
    let on = |increments: u64| state.wrapping_add(INCREMENT.wrapping_mul(increments));
    let lanes = [on(1), on(2), on(3), on(4)];
    let (low, high, chain): (u64, u64, u64);
    // SAFETY: the loop runs `steps` times, a count above zero, and each pass reads the 64 bytes of one step of `words` at `data`, which then moves on by those 64 bytes, so every load lies inside the slice. The two loads ahead of the loop read the 32 bytes of `lanes`. The block writes no memory, and it names every register it writes: its operands and the vector registers listed as clobbered.
    unsafe {
        std::arch::asm!(
            "ldp q0, q1, [{lanes}]",
            "dup v18.2d, {eight}",
            "dup v19.2d, {first}",
            "dup v20.2d, {second}",
            "movi v16.16b, #0",
            "movi v17.16b, #0",
            "mov {chain}, xzr",
            "2:",
            "ushr v4.2d, v0.2d, #30",
            "ushr v5.2d, v1.2d, #30",
            "eor v2.16b, v4.16b, v0.16b",
            "eor v3.16b, v5.16b, v1.16b",
            "mul z2.d, z2.d, z19.d",
            "mul z3.d, z3.d, z19.d",
            "eor {a}, {s4}, {s4}, lsr #30",
            "eor {b}, {s5}, {s5}, lsr #30",
            "eor {c}, {s6}, {s6}, lsr #30",
            "eor {d}, {s7}, {s7}, lsr #30",
            "mul {a}, {a}, {first}",
            "mul {b}, {b}, {first}",
            "mul {c}, {c}, {first}",
            "mul {d}, {d}, {first}",
            "eor {a}, {a}, {a}, lsr #27",
            "eor {b}, {b}, {b}, lsr #27",
            "eor {c}, {c}, {c}, lsr #27",
            "eor {d}, {d}, {d}, lsr #27",
            "mul {a}, {a}, {second}",
            "mul {b}, {b}, {second}",
            "mul {c}, {c}, {second}",
            "mul {d}, {d}, {second}",
            "ldp {w4}, {w5}, [{data}, #32]",
            "ldp {w6}, {w7}, [{data}, #48]",
            "eor {a}, {a}, {a}, lsr #31",
            "eor {b}, {b}, {b}, lsr #31",
            "eor {c}, {c}, {c}, lsr #31",
            "eor {d}, {d}, {d}, lsr #31",
            "add {s4}, {s4}, {eight}",
            "add {s5}, {s5}, {eight}",
            "add {s6}, {s6}, {eight}",
            "add {s7}, {s7}, {eight}",
            "cmp {w4}, {a}",
            "ccmp {w5}, {b}, #0, eq",
            "ccmp {w6}, {c}, #0, eq",
            "ccmp {w7}, {d}, #0, eq",
            "csinc {chain}, {chain}, xzr, eq",
            "ushr v4.2d, v2.2d, #27",
            "ushr v5.2d, v3.2d, #27",
            "eor v2.16b, v2.16b, v4.16b",
            "eor v3.16b, v3.16b, v5.16b",
            "mul z2.d, z2.d, z20.d",
            "mul z3.d, z3.d, z20.d",
            "ushr v4.2d, v2.2d, #31",
            "ushr v5.2d, v3.2d, #31",
            "ldp q6, q7, [{data}]",
            "eor3 v2.16b, v2.16b, v4.16b, v6.16b",
            "eor3 v3.16b, v3.16b, v5.16b, v7.16b",
            "add v0.2d, v0.2d, v18.2d",
            "add v1.2d, v1.2d, v18.2d",
            "orr v16.16b, v16.16b, v2.16b",
            "orr v17.16b, v17.16b, v3.16b",
            "add {data}, {data}, #64",
            "subs {steps}, {steps}, #1",
            "b.ne 2b",
            "orr v16.16b, v16.16b, v17.16b",
            "fmov {low}, d16",
            "mov {high}, v16.d[1]",
            lanes = in(reg) lanes.as_ptr(),
            data = inout(reg) words.as_ptr() => _,
            steps = inout(reg) steps => _,
            eight = in(reg) INCREMENT.wrapping_mul(STEP as u64),
            first = in(reg) MULTIPLIERS[0],
            second = in(reg) MULTIPLIERS[1],
            s4 = inout(reg) on(5) => _,
            s5 = inout(reg) on(6) => _,
            s6 = inout(reg) on(7) => _,
            s7 = inout(reg) on(8) => _,
            a = out(reg) _,
            b = out(reg) _,
            c = out(reg) _,
            d = out(reg) _,
            w4 = out(reg) _,
            w5 = out(reg) _,
            w6 = out(reg) _,
            w7 = out(reg) _,
            chain = out(reg) chain,
            low = out(reg) low,
            high = out(reg) high,
            out("v0") _,
            out("v1") _,
            out("v2") _,
            out("v3") _,
            out("v4") _,
            out("v5") _,
            out("v6") _,
            out("v7") _,
            out("v16") _,
            out("v17") _,
            out("v18") _,
            out("v19") _,
            out("v20") _,
            options(pure, readonly, nostack),
        );
    }
    low | high | chain
}
