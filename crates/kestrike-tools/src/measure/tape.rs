//! [`write`] produces one tape per workload and seed. Each draw uses the first SplitMix64 output for
//! its state.

use std::io::{self, Write};

use super::workload::{DURATION_MAX_S, POPULATION_MAX, RATE_MAX, Workload};

pub const FORM: u64 = 1;

/// Stream `c` starts at `splitmix(seed) + c * 2^STREAM_BITS` modulo 2^64. The assertion keeps every
/// index a tape draws below 2^STREAM_BITS, so for a fixed seed the streams 1 to 4 occupy disjoint
/// state ranges.
const STREAM_BITS: u32 = 40;
const _: () = assert!(POPULATION_MAX + RATE_MAX * DURATION_MAX_S <= 1 << STREAM_BITS);

/// The first output of a SplitMix64 generator whose state starts at `state` (Steele, Lea and Flood,
/// *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014).
fn splitmix(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// The inner `splitmix` makes the offset between adjacent seeds' stream starts seed-dependent.
pub fn draw(seed: u64, c: u64, i: u64) -> u64 {
    splitmix(
        splitmix(seed)
            .wrapping_add(c.wrapping_shl(STREAM_BITS))
            .wrapping_add(i),
    )
}

#[derive(Debug)]
pub enum TapeError {
    /// `write` returns `Seed` before writing any bytes if `seed` falls outside `workload.seeds()`.
    Seed,
    Write(io::Error),
}

impl From<io::Error> for TapeError {
    fn from(error: io::Error) -> Self {
        TapeError::Write(error)
    }
}

/// `weights` has a positive sum. A sum of 2^64 or more exceeds every draw, so the draw itself is the
/// point.
fn classes(weights: &[u64]) -> impl Fn(u64, u64) -> usize {
    let running: Vec<u128> = weights
        .iter()
        .scan(0, |sum, weight| {
            *sum += u128::from(*weight);
            Some(*sum)
        })
        .collect();
    let total = u64::try_from(running[running.len() - 1]).ok();
    move |seed, key| {
        let draw = draw(seed, 4, key);
        let point = u128::from(total.map_or(draw, |total| draw % total));
        running.partition_point(|&sum| sum <= point)
    }
}

/// `rate` is positive, and the workload bounds keep `i * 10^6 / rate` within `u64`.
fn offset_us(i: u64, rate: u64) -> u64 {
    u64::try_from(u128::from(i) * 1_000_000 / u128::from(rate)).expect("the offset fits in u64")
}

/// On [`TapeError::Write`], `out` may hold a partial tape.
pub fn write(workload: &Workload, seed: u64, out: &mut impl Write) -> Result<(), TapeError> {
    if !workload.seeds().contains(&seed) {
        return Err(TapeError::Seed);
    }
    let class_of = classes(workload.weights());
    let population = workload.population_objects();
    let rate = workload.requests_per_second();
    let share = workload.miss_share();
    writeln!(
        out,
        "{{\"form\":{FORM},\"kind\":{},\"seed\":{seed},\"workload_sha256\":\"{}\"}}",
        quoted(workload.kind()),
        workload.sha256()
    )?;
    writeln!(out, "{{\"section\":\"load\",\"rows\":{population}}}")?;
    for key in 0..population {
        let class = class_of(seed, key);
        writeln!(out, "[null,\"fill\",{key},{class},1]")?;
    }
    let rows = rate * workload.steady_s().max(workload.restart_span_s());
    writeln!(
        out,
        "{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}"
    )?;
    let mut misses = 0;
    for i in 0..rows {
        let key = if draw(seed, 1, i) % share.denominator() < share.numerator() {
            misses += 1;
            population + misses - 1
        } else {
            draw(seed, 2, i) % population
        };
        let (offset, class) = (offset_us(i, rate), class_of(seed, key));
        writeln!(out, "[{offset},\"get\",{key},{class},1]")?;
    }
    writeln!(out, "{{\"section\":\"saturation\",\"rows\":{population}}}")?;
    for i in 0..population {
        let key = draw(seed, 3, i) % population;
        let class = class_of(seed, key);
        writeln!(out, "[null,\"get\",{key},{class},1]")?;
    }
    Ok(out.flush()?)
}

pub fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if u32::from(c) < 0x20 => out.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

#[cfg(test)]
#[path = "tape_tests.rs"]
mod tests;
