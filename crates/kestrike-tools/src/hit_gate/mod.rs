//! The rules of the hit-latency gate and the inputs they read.
//!
//! A rule returns a value or a [`Refusal`]. A refusal of kind [`Kind::Refused`] holds the gate's own
//! sentence for an input it refuses; one of kind [`Kind::Fault`] holds the library's sentence for an
//! input the gate's rules cannot read. The module communicates outcomes through return values alone.

mod constants;
mod documents;
mod number;
mod parse;
mod read;
mod refusal;
#[cfg(test)]
pub(crate) mod test_support;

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

#[cfg(test)]
#[path = "product_tests.rs"]
mod product_tests;
