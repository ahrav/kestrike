//! [`write`] produces one tape per workload and seed. Each draw mixes its counter and its seed with
//! SplitMix64 and joins the two by exclusive or.

use std::io::{self, Write};

use super::workload::{DURATION_MAX_S, POPULATION_MAX, RATE_MAX, SEED_LIMIT, Workload};

pub const FORM: u64 = 1;

/// Stream `c` counts from `c * 2^STREAM_BITS` modulo 2^64. The first assertion keeps every index a
/// tape draws below 2^STREAM_BITS, so the streams 1 to 4 occupy disjoint counter ranges. The
/// second assertion keeps every valid seed below the first counter of stream 1.
const STREAM_BITS: u32 = 40;
const _: () = assert!(POPULATION_MAX + RATE_MAX * DURATION_MAX_S <= 1 << STREAM_BITS);
const _: () = assert!(SEED_LIMIT <= 1 << STREAM_BITS);

/// The first output of a SplitMix64 generator whose state starts at `state` (Steele, Lea and Flood,
/// *Fast Splittable Pseudorandom Number Generators*, OOPSLA 2014).
fn splitmix(state: u64) -> u64 {
    let mut z = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// For fixed `c` and `i`, every seed uses the same counter.
pub fn draw(seed: u64, c: u64, i: u64) -> u64 {
    let counter = (c << STREAM_BITS).wrapping_add(i);
    splitmix(splitmix(counter) ^ splitmix(seed))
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

/// `weights` has a positive sum.
fn classes(weights: &[u64]) -> impl Fn(u64, u64) -> usize {
    let running: Vec<u128> = weights
        .iter()
        .scan(0, |sum, weight| {
            *sum += u128::from(*weight);
            Some(*sum)
        })
        .collect();
    let total = running[running.len() - 1];
    move |seed, key| {
        let point = u128::from(draw(seed, 4, key)) % total;
        running.partition_point(|&sum| sum <= point)
    }
}

/// `rate` is positive, and the workload bounds keep `i * 10^6 / rate` within `u64`.
fn offset_us(i: u64, rate: u64) -> u64 {
    u64::try_from(u128::from(i) * 1_000_000 / u128::from(rate)).expect("the offset fits in u64")
}

/// `Tape` yields the rows of one workload and seed in tape order within each section; [`write`]
/// prints these rows.
#[derive(Clone, Copy, Debug)]
pub struct Tape<'w> {
    workload: &'w Workload,
    seed: u64,
}

const _: () = assert!(RATE_MAX <= 1_000_000);

impl<'w> Tape<'w> {
    pub fn of(workload: &'w Workload, seed: u64) -> Option<Tape<'w>> {
        let listed = workload.seeds().contains(&seed);
        listed.then_some(Tape { workload, seed })
    }

    pub fn load(&self) -> impl Iterator<Item = u64> + use<> {
        0..self.workload.population_objects()
    }

    pub fn open_rows(&self) -> u64 {
        let workload = self.workload;
        workload.requests_per_second() * workload.steady_s().max(workload.restart_span_s())
    }

    /// Each item is a row's offset from its phase's origin in microseconds and its key.
    pub fn open(&self) -> impl Iterator<Item = (u64, u64)> + use<> {
        let (seed, population) = (self.seed, self.workload.population_objects());
        let (rate, share) = (
            self.workload.requests_per_second(),
            self.workload.miss_share(),
        );
        let mut misses = 0;
        (0..self.open_rows()).map(move |i| {
            let key = if draw(seed, 1, i) % share.denominator() < share.numerator() {
                misses += 1;
                population + misses - 1
            } else {
                draw(seed, 2, i) % population
            };
            (offset_us(i, rate), key)
        })
    }

    pub fn saturation(&self) -> impl Iterator<Item = u64> + Clone + use<> {
        let (seed, population) = (self.seed, self.workload.population_objects());
        (0..population).map(move |i| draw(seed, 3, i) % population)
    }

    pub fn bytes(&self) -> impl Fn(u64) -> u64 + use<'w> {
        let (seed, sizes) = (self.seed, self.workload.object_bytes());
        let class_of = classes(self.workload.weights());
        move |key| sizes[class_of(seed, key)]
    }
}
/// On [`TapeError::Write`], `out` may hold a partial tape.
pub fn write(workload: &Workload, seed: u64, out: &mut impl Write) -> Result<(), TapeError> {
    let tape = Tape::of(workload, seed).ok_or(TapeError::Seed)?;
    let class_of = classes(workload.weights());
    let population = workload.population_objects();
    let rate = workload.requests_per_second();
    writeln!(
        out,
        "{{\"form\":{FORM},\"kind\":{},\"seed\":{seed},\"workload_sha256\":\"{}\"}}",
        quoted(workload.kind()),
        workload.sha256()
    )?;
    writeln!(out, "{{\"section\":\"load\",\"rows\":{population}}}")?;
    for key in tape.load() {
        let class = class_of(seed, key);
        writeln!(out, "[null,\"fill\",{key},{class},1]")?;
    }
    let rows = tape.open_rows();
    writeln!(
        out,
        "{{\"section\":\"open\",\"rows\":{rows},\"rate\":{rate}}}"
    )?;
    for (offset, key) in tape.open() {
        let class = class_of(seed, key);
        writeln!(out, "[{offset},\"get\",{key},{class},1]")?;
    }
    writeln!(out, "{{\"section\":\"saturation\",\"rows\":{population}}}")?;
    for key in tape.saturation() {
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
