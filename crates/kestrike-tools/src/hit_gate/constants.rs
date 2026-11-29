//! The gate's constants: the paths it reads, the names and key sets of its qualification, the quantiles,
//! the bounds of a cell and of a read, and the two patterns of a samples line and a digest.
//!
//! Each pattern matches a whole text. A digit of [`SAMPLES`] is a code point of category `Nd`, as
//! [`is_digit`] holds it, so `٣` is a digit and `²` is not.

use std::sync::LazyLock;

use crate::classes::is_digit;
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
pub const PROTOCOL_KEYS: [&str; 9] = [
    "null_blocks",
    "blocks",
    "repeats",
    "requests",
    "max_lag_us",
    "position_hits",
    "max_non_hits",
    "band_coverage",
    "tolerance_ms",
];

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

/// The most bytes a read takes when its caller names no limit: 1 GiB.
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

/// The whole-text pattern `[0-9a-f]{64}`: a SHA-256 digest in lowercase hexadecimal.
#[derive(Clone, Copy, Debug)]
pub struct DigestPattern;

pub const DIGEST: DigestPattern = DigestPattern;

impl DigestPattern {
    /// Whether all of `text` is 64 digits of `0` to `9` and `a` to `f`.
    pub fn fullmatch(self, text: &Text) -> bool {
        text.as_bytes().len() == 64 && text.as_bytes().iter().all(|&byte| hex_digit(byte))
    }
}

fn hex_digit(byte: u8) -> bool {
    byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
}

/// The whole-text pattern `samples (\d+) hits (\d+) sha256 ([0-9a-f]{64})`: the line a hit-gate cell
/// prints for its samples file.
#[derive(Clone, Copy, Debug)]
pub struct SamplesPattern;

pub const SAMPLES: SamplesPattern = SamplesPattern;

impl SamplesPattern {
    /// The three groups when all of `text` matches: the sample count's digits, the hit count's digits
    /// and the digest; none otherwise.
    pub fn fullmatch(self, text: &Text) -> Option<[Text; 3]> {
        let rest = text.as_bytes().strip_prefix(b"samples ")?;
        let (count, rest) = digits(rest)?;
        let rest = rest.strip_prefix(b" hits ")?;
        let (hits, rest) = digits(rest)?;
        let digest = rest.strip_prefix(b" sha256 ")?;
        let digest = Text::from(std::str::from_utf8(digest).ok()?);
        DIGEST.fullmatch(&digest).then_some([count, hits, digest])
    }
}

/// The run of one or more digits that `bytes` starts with, as its text, and the bytes after it. A text's
/// bytes are UTF-8 with a surrogate in its three-byte form, so the run ends at a code point's start.
fn digits(bytes: &[u8]) -> Option<(Text, &[u8])> {
    let mut end = 0;
    for chunk in bytes.utf8_chunks() {
        let valid = chunk.valid();
        let run = valid
            .char_indices()
            .find(|&(_, c)| !is_digit(c))
            .map_or(valid.len(), |(at, _)| at);
        end += run;
        if run < valid.len() || !chunk.invalid().is_empty() {
            break;
        }
    }
    let run = std::str::from_utf8(&bytes[..end]).expect("a run of digits is UTF-8");
    (end > 0).then(|| (Text::from(run), &bytes[end..]))
}

#[cfg(test)]
#[path = "constants_tests.rs"]
mod tests;
