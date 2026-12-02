//! The rules of the hit-latency gate and the inputs they read.
//!
//! A rule returns a value or a [`Refusal`], whose [`Kind`] says who words its sentence: the gate's rules
//! ([`Kind::Refused`]), or the library where those rules word none ([`Kind::Fault`]). The rules return
//! their outcomes, and [`write_receipt`] writes the file its path names.

mod admission;
pub(crate) mod binding;
mod campaign;
mod cell;
mod command;
mod constants;
mod documents;
mod generator;
pub(crate) mod judgment;
mod number;
pub(crate) mod parse;
mod qualification;
mod read;
mod refusal;
#[cfg(test)]
pub(crate) mod run_support;
mod safety;
pub(crate) mod statistics;
#[cfg(test)]
pub(crate) mod test_support;
mod tree;
mod write;

pub use admission::{Admitted, Lane, admit};
pub use binding::{Bound, bound_samples};
pub use campaign::{Counts, Position, campaign_id, campaign_seed, draw, schedule};
pub use cell::{compare, judge_cell, pacing, worst};
pub use command::run;
pub use constants::{
    ADMITTED, ATTEMPTED, DIGEST, DigestPattern, END, ENVELOPE, GAMMA, GATED, HEADER_KEYS, INTENDED,
    MANIFEST, MAX_CELL_SAMPLES, MAX_REQUESTS, MAX_RUNS, NOMINAL, OBLIGATIONS, OPT_LEVEL, PHASES,
    PROTOCOL_COUNTS, PROTOCOL_KEYS, QUALIFICATION_KEYS, QUANTILES, READ_LIMIT, RECORD, RUN_FIELDS,
    SAMPLES, SERVE_MARGIN_S, SOURCE, STRATA, STRATUM, SamplesPattern, U64,
};
pub use documents::{ObligationIds, obligation_ids, read_document};
pub use judgment::{judge, render};
pub use number::{integer, positive};
pub use parse::parse;
pub use qualification::{check, declared_cells, revisions, undeclared};
pub use read::{Form, read_file, read_open};
pub use refusal::{Kind, Refusal};
pub use safety::safety_gaps;
pub use statistics::{
    Arm, Run, Sample, Stratum, arm_stats, hit_latencies, lag_us, latency_us, microseconds, ms,
    quantile, routed, wait_us,
};
pub use tree::{TREE_DEPTH, TREE_ENTRIES, plain_tree};
pub use write::write_receipt;
