//! [`write`] produces one tape per workload and seed. Each draw uses the first SplitMix64 output for
//! its state.

use std::io::{self, Write};

use super::workload::Workload;

pub const FORM: u64 = 1;

/// The first output of a SplitMix64 generator whose state starts at `seed + c * 2^40 + i`, wrapping
/// at 2^64 (Steele, Lea and Flood, *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014).
pub fn draw(seed: u64, c: u64, i: u64) -> u64 {
    let state = seed.wrapping_add(c.wrapping_shl(40)).wrapping_add(i);
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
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

struct Classes {
    running: Vec<u64>,
}

impl Classes {
    fn new(weights: &[u64]) -> Self {
        let running = weights
            .iter()
            .scan(0u64, |sum, weight| {
                *sum += weight;
                Some(*sum)
            })
            .collect();
        Classes { running }
    }

    fn class(&self, seed: u64, key: u64) -> usize {
        let total = *self
            .running
            .last()
            .expect("a workload holds one class or more");
        let point = draw(seed, 4, key) % total;
        self.running.partition_point(|&sum| sum <= point)
    }
}

pub fn open_rows(workload: &Workload) -> u64 {
    workload.requests_per_second() * workload.steady_s().max(workload.restart_span_s())
}

pub fn offset_us(i: u64, rate: u64) -> u64 {
    u64::try_from(u128::from(i) * 1_000_000 / u128::from(rate)).expect("the offset fits in u64")
}

pub fn write(workload: &Workload, seed: u64, out: &mut impl Write) -> Result<(), TapeError> {
    if !workload.seeds().contains(&seed) {
        return Err(TapeError::Seed);
    }
    let classes = Classes::new(workload.weights());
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
        let class = classes.class(seed, key);
        writeln!(out, "[null,\"fill\",{key},{class},1]")?;
    }
    let rows = open_rows(workload);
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
        let (offset, class) = (offset_us(i, rate), classes.class(seed, key));
        writeln!(out, "[{offset},\"get\",{key},{class},1]")?;
    }
    writeln!(out, "{{\"section\":\"saturation\",\"rows\":{population}}}")?;
    for i in 0..population {
        let key = draw(seed, 3, i) % population;
        let class = classes.class(seed, key);
        writeln!(out, "[null,\"get\",{key},{class},1]")?;
    }
    out.flush()?;
    Ok(())
}

fn quoted(text: &str) -> String {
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
