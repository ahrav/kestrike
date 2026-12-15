//! The gate's constants: the paths it reads, the names and key sets of its qualification, the quantiles,
//! the bounds of a cell and of a read, and the two patterns of a samples line and a digest.
//!
//! Each pattern matches a whole text. In [`SAMPLES`], `\d` matches the decimal digits of Unicode 13.0
//! (category `Nd`), the class [`python::DIGIT`](crate::python::DIGIT) holds, so `٣` is a digit. `²`
//! (U+00B2) has category `No`, and Unicode 13.0 leaves U+16AC0 unassigned (`Cn`); Unicode 14.0
//! assigned it as a digit. [`SAMPLES`] rejects both characters in its decimal fields.

use std::sync::LazyLock;

use regex::Regex;

use crate::classes::compiled;
use crate::json::{Integer, Object, Value};
use crate::text::Text;

/// The hardware manifest's path under the checkout's top level.
pub const MANIFEST: &str = crate::hardware_lane::MANIFEST;

/// The obligation catalog's path under the checkout's top level.
pub const OBLIGATIONS: &str = crate::orderings::check::OBLIGATIONS;

/// The envelope of a gate receipt: `{"version": 1, "section": "hit-gate"}`.
pub static ENVELOPE: LazyLock<Value> = LazyLock::new(|| {
    let mut envelope = Object::new();
    envelope.insert("version", Value::Integer(Integer::from(1_u64)));
    envelope.insert("section", Value::String(Text::from("hit-gate")));
    Value::Object(envelope)
});

/// The qualification's phases, in the order the manifest must list them.
pub const PHASES: [&str; 4] = ["idle", "publish", "takeover", "scan"];

/// The workload every qualification must declare.
pub const NOMINAL: &str = "request-weighted";

/// Each quantile's name with its numerator and denominator, in the order a judgment computes them.
pub const QUANTILES: [(&str, (u64, u64)); 4] = [
    ("p50", (1, 2)),
    ("p90", (9, 10)),
    ("p99", (99, 100)),
    ("p999", (999, 1000)),
];

/// The quantiles a judgment gates on.
pub const GATED: [&str; 2] = ["p90", "p99"];

/// The keys a qualification holds, each exactly once.
pub const QUALIFICATION_KEYS: [&str; 12] = [
    "profile",
    "cell",
    "workloads",
    "offered_rate",
    "min_hits",
    "build_environment",
    "phases",
    "protocol",
    "pacing",
    "recovery",
    "preservation",
    "interface",
];

/// The protocol's counts, each null or a whole number from 1 to [`MAX_CELL_SAMPLES`].
pub const PROTOCOL_COUNTS: [&str; 6] = [
    "null_blocks",
    "blocks",
    "repeats",
    "requests",
    "max_lag_us",
    "position_hits",
];

/// The keys a protocol holds: [`PROTOCOL_COUNTS`] first, then the three others.
pub const PROTOCOL_KEYS: [&str; 9] = {
    let [a, b, c, d, e, f] = PROTOCOL_COUNTS;
    [
        a,
        b,
        c,
        d,
        e,
        f,
        "max_non_hits",
        "band_coverage",
        "tolerance_ms",
    ]
};

/// The strata of a sample.
pub const STRATA: [&str; 4] = ["hit", "miss", "refused", "error"];

/// The keys a samples header holds, each exactly once.
pub const HEADER_KEYS: [&str; 10] = [
    "workload",
    "records",
    "weights",
    "rate",
    "requests",
    "seed",
    "previous",
    "slots",
    "source",
    "started_unix_ms",
];

/// The fields a run's lane episode is built from, in the order its identity names them.
pub const RUN_FIELDS: [&str; 7] = [
    "campaign", "workload", "phase", "permille", "block", "slot", "repeat",
];

/// The index in a sample, a list of seven, of its intended send in microseconds.
pub const INTENDED: usize = 0;
/// The index of a sample's first attempt in microseconds.
pub const ATTEMPTED: usize = 1;
/// The index of a sample's admission in microseconds.
pub const ADMITTED: usize = 2;
/// The index of a sample's end in microseconds.
pub const END: usize = 3;
/// The index of a sample's record, an index of its workload's records.
pub const RECORD: usize = 4;
/// The index of a sample's stratum, one of [`STRATA`].
pub const STRATUM: usize = 5;
/// The index of a sample's client source.
pub const SOURCE: usize = 6;

/// 2⁶⁴, the modulus of the seeded draw; an integer test's default upper bound is one less.
pub const U64: u128 = 1 << 64;

/// The increment of the seeded draw's mixing function.
pub const GAMMA: u64 = 0x9E37_79B9_7F4A_7C15;

/// The largest size a file may report for a read whose caller names no limit: 1 GiB.
pub const READ_LIMIT: u64 = 1 << 30;

/// The most requests one run of a cell declares.
pub const MAX_REQUESTS: u64 = 1 << 22;

/// The most runs one cell holds.
pub const MAX_RUNS: u64 = 4096;

/// The most samples one cell holds.
pub const MAX_CELL_SAMPLES: u64 = 1 << 25;

/// The seconds a run's plan ends before the owner's serving window closes.
pub const SERVE_MARGIN_S: u64 = 120;

/// The variable the qualification's build environment must pin.
pub const OPT_LEVEL: &str = "CARGO_PROFILE_DEV_OPT_LEVEL";

static DIGEST_TEXT: LazyLock<Regex> = LazyLock::new(|| compiled(r"\A[0-9a-f]{64}\z"));

static SAMPLES_LINE: LazyLock<Regex> = LazyLock::new(|| {
    compiled(&format!(
        r"\Asamples ({digit}+) hits ({digit}+) sha256 ([0-9a-f]{{64}})\z",
        digit = *crate::python::DIGIT
    ))
});

/// The whole-text pattern `[0-9a-f]{64}`: a SHA-256 digest in lowercase hexadecimal.
#[derive(Clone, Copy, Debug)]
pub struct DigestPattern;

pub const DIGEST: DigestPattern = DigestPattern;

impl DigestPattern {
    /// Whether all of `text` is 64 digits of `0` to `9` and `a` to `f`.
    pub fn fullmatch(self, text: &Text) -> bool {
        text.as_bytes().len() == 64 && text.to_str().is_some_and(|text| DIGEST_TEXT.is_match(text))
    }
}

/// The whole-text pattern `samples (\d+) hits (\d+) sha256 ([0-9a-f]{64})`: the line a hit-gate cell
/// prints for its samples file. `\d` matches a decimal digit of Unicode 13.0 (category `Nd`) in any
/// script, the class `python::DIGIT` of this crate holds.
#[derive(Clone, Copy, Debug)]
pub struct SamplesPattern;

pub const SAMPLES: SamplesPattern = SamplesPattern;

impl SamplesPattern {
    /// The three groups when all of `text` matches: the sample count's digits, the hit count's digits
    /// and the digest; none otherwise.
    pub fn fullmatch(self, text: &Text) -> Option<[Text; 3]> {
        let groups = SAMPLES_LINE.captures(text.to_str()?)?;
        Some([1, 2, 3].map(|at| Text::from(&groups[at])))
    }
}

#[cfg(test)]
#[path = "constants_tests.rs"]
mod tests;
