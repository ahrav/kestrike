//! The fixture writers share the command line, the case text, the `quint run` call and the rewrite of each
//! trace's `#meta`.
//!
//! A writer reads `quint/<model>.qnt` once: its digest and every model copy, which holds the same bytes,
//! come from that read. It runs its traces in order. For each trace it creates `<output>/<name>/`, which
//! must be new, and writes the model and `case.qnt` there. It removes an entry at `<output>/<name>.itf.json`,
//! so the trace it reads next is one this run's Quint wrote, and runs Quint in `<output>/<name>/` with
//! `--out-itf ../<name>.itf.json`: Quint expands `{seq}` in that argument, which holds the trace's name and
//! no part of `<output>`. It checks that the trace contains `trace.steps + 1` states, writes the trace with
//! `#meta` replaced as the model's [`Style`] states to a new file in `<output>/<name>/`, and renames that
//! file over `<output>/<name>.itf.json`. The first failure ends the run with exit 1 and a diagnostic on
//! standard error, or exit 120 when that diagnostic cannot be written; earlier traces remain on disk.
//!
//! The writer opens every path by name and trusts `<output>`: a process that changes entries there during
//! a run can redirect the writer's and Quint's files.

pub mod args;
pub mod case;
pub mod loss;
pub mod quint;

#[cfg(test)]
mod args_tests;
#[cfg(test)]
#[path = "../fixtures_tests.rs"]
pub(crate) mod tests;

mod pooled;
mod write;

pub(crate) use pooled::trace_fields;
pub use pooled::{OutputPolicy, PoolStyle, Pooled, Validate, accept, write_pooled};

// A module compiled for every target calls `close`.
pub(crate) use write::close;
pub use write::{Model, Rewrite, Style, Trace, keep, traces, write, write_flagged};
// Outside `write`, only modules compiled for Linux call `drained` and `fits`.
#[cfg(target_os = "linux")]
pub(crate) use write::{drained, fits};

#[cfg(test)]
pub(crate) use write::{arguments, generate, generate_closing, read_trace, replace};
