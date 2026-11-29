//! The inputs of the hit-latency gate's rules: its refusal, a bounded file read, a JSON parse, two number
//! tests, the reads of the hardware manifest and the obligation catalog, and the gate's constants.
//!
//! The reads and the parse return a value or a [`Refusal`]. A refusal of kind [`Kind::Refused`] holds the
//! gate's own sentence for an input it refuses; one of kind [`Kind::Fault`] holds the library's sentence
//! for an input the gate's rules cannot read at all, naming the input and the field. The module judges
//! nothing, prints nothing, reads no clock and writes no file: its one effect is the read of each file its
//! caller names, through one open descriptor per file.

mod cell;
mod constants;
mod documents;
mod number;
mod parse;
mod read;
mod refusal;
mod statistics;
#[cfg(test)]
pub(crate) mod test_support;

pub use cell::{compare, judge_cell, pacing, worst};
pub use constants::{
    ADMITTED, ATTEMPTED, DIGEST, DigestPattern, END, ENVELOPE, GAMMA, GATED, HEADER_KEYS, INTENDED,
    MANIFEST, MAX_CELL_SAMPLES, MAX_REQUESTS, MAX_RUNS, NOMINAL, OBLIGATIONS, OPT_LEVEL, PHASES,
    PROTOCOL_COUNTS, PROTOCOL_KEYS, QUALIFICATION_KEYS, QUANTILES, READ_LIMIT, RECORD, RUN_FIELDS,
    SAMPLES, SERVE_MARGIN_S, SOURCE, STRATA, STRATUM, SamplesPattern, U64,
};
pub use documents::{ObligationIds, obligation_ids, read_document};
pub use number::{integer, positive};
pub use parse::parse;
pub use read::{Form, read_file, read_open};
pub use refusal::{Kind, Refusal};
pub use statistics::{
    Arm, Run, Sample, Stratum, arm_stats, hit_latencies, lag_us, latency_us, microseconds, ms,
    quantile, routed, wait_us,
};

#[cfg(test)]
#[path = "product_tests.rs"]
mod product_tests;
